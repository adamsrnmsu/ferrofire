<p align="center">
  <img src="docs/logo.jpg" alt="ferrofire: a phoenix of fire rising from an anvil" width="420">
</p>

# ferrofire

**The fire phēnix rises from.**

ferrofire is the **F**ield-to-**I**nfrastructure **R**untime **E**ngine: the simulated plant behind a
[phēnix](https://github.com/sandialabs/sceptre-phenix) / SCEPTRE cyber range.

## What we are building

A SCEPTRE range has three layers:

1. **The process**: a simulator (a *provider*) that computes what the physical plant is doing, such as water
   levels, valve positions or bus voltages, many times a second.
2. **The field devices**: the RTUs and PLCs. Each one is a VM that takes the values it cares about from the
   provider, runs the device's own logic, and serves them to the control system over real industrial protocols
   (Modbus, DNP3, IEC 60870-5-104 and others). Commands from the control system (open a valve, trip a breaker)
   go back through the device to the provider.
3. **The control system**: OPC, SCADA, HMI and historian VMs that talk to the field devices exactly as they would
   to real hardware, and that red and blue teams attack and defend.

[**bennu**](https://github.com/sandialabs/sceptre-bennu) is SCEPTRE's toolkit for layers 1 and 2: its
**field device** (`bennu-field-deviced`) is the software RTU, and it also ships providers (a Simulink bridge and
Python power-flow solvers) that layer 1 runs.

ferrofire covers both layers, in Rust, as drop-ins for bennu's pieces:

| | Replaces | Status |
|---|---|---|
| **Provider** (`ferrofire run`): a simple, fast process and power-flow simulator from a YAML model, no MATLAB, Simulink or PowerWorld | bennu's Simulink provider and PyPower solver | **Working**: runs the waterway range today with stock bennu RTUs |
| **Field device**: the software RTU, speaking the same protocols and config files as `bennu-field-deviced`, plus more OT protocols | `bennu-field-deviced` | **In progress**: [spec](docs/field-device-spec.md); `ferrofire field-device --file config.xml`. Working: Modbus/TCP server (byte-equal to stock bennu on the recorded transcripts, [notes](conformance/README.md#modbustcp)), DNP3 (also over UDP, `udp://ip:port`, which stock bennu does not have), IEC 61850 (MMS server, GOOSE publisher and subscriber, [notes](docs/field-device-iec61850.md)), MQTT client with Sparkplug B ([notes](docs/field-device-mqtt.md): Mosquitto, Paho and an Eclipse Tahu host as peers, no stock oracle), ICCP/TASE.2 server, conformance blocks 1-2 ([notes](docs/field-device-iccp.md)): checked only against our own reading of the standard; the TASE.2 object layouts are not yet verified against IEC 60870-6-503/-802. SCPI instrument server on raw TCP 5025, HiSLIP 4880 and VXI-11, with one status system shared by every session ([notes](docs/field-device-scpi.md): PyVISA and lxi-tools as peers, no stock oracle), Modbus client and DNP3 master, each as a stock bennu fd-client drop-in or as a polling FEP/gateway (`<mode>`; [notes](docs/field-device-clients.md): transcripts equal to the stock clients' against the stock servers). Modbus and DNP3 also on serial endpoints. Runs behind bennu's own physics providers, OpenDSS and HELICS among them, with the same registers as stock ([bench/physics](bench/physics/README.md)). BACnet/IP server and client through an external module (stock `<bacnet-server>` and `<bacnet-client>` elements unchanged; transcripts equal to stock's but for listed divergences, [notes](conformance/README.md#bacnetip)). IEC 60870-5-104 server (probe transcripts equal to stock's in single- and double-point mode, [notes](conformance/README.md#iec-60870-5-104)) and client (transcript equal to the stock client's against the stock server; also a polling FEP, `<mode>fep`) |
| **Modules**: a protocol as a separate program in any language, started, fed and stopped by the field device over ffmod/1 (JSON lines on stdio or a socket) or bennu's own channels; a `module.json` makes a stock `<comms>` element start it ([docs/modules.md](docs/modules.md)) | none (every bennu protocol is compiled in) | **Working**: BACnet/IP on bacpypes3 ([modules/bacnet](modules/bacnet/README.md)) |
| **Tools** (`probe`, `top`, `doctor`, `log`, `explain`, `scpi`): read and write tags, play timed inject scripts, record, diff RTUs against the provider, watch live values and staleness, check a range's health, toggle logging on a running process; `ferrofire scpi` is a client for SCPI instruments (the field device's included; raw socket, HiSLIP and VXI-11 resources) with `--check` and `--json` ([notes](docs/field-device-scpi.md#ferrofire-scpi)) | `bennu-probe`, reading log files | **Working**: proven live on the waterway range ([captures](docs/live-tools/README.md)) |

![ferrofire top on the waterway range: live tag values, age, quality and trend, with a log pane](docs/img/top.png)

*`ferrofire top` attached to the provider on the live waterway range. When the provider stops, every tag turns
`STALE` within the configured age ([screenshot](docs/img/top-stale.png)).*

The wire between layers 1 and 2 is documented as [datagram v1](docs/datagram-v1.md), and every claim about it is
measured: see [Results at a glance](docs/results.md).

## The name

- **Ferro** is iron, the metal that rusts. ferrofire is written in Rust.
- **Fire** is the forge, where raw iron becomes something useful.
- **phēnix** is named for the phoenix, which rises from fire. ferrofire is the
  process that a phēnix range rises from: the simulated plant behind the RTUs,
  SCADA and HMI.

_Formerly rustbelt._

## What it is

- One Rust binary that simulates a physical process and its power system in real time.
- Models are plain YAML files. No MATLAB, Simulink or PowerWorld.
- It serves its values to stock bennu field devices (RTUs), exactly like the providers SCEPTRE ships today.
- Built for **simple** processes: tanks, pipes, valves, pumps, locks, and steady-state AC power flow.

## What it is not

- Not an electromagnetic-transient or transient-stability simulator.
- Not a full Simulink replacement for complex models.
- No optimal power flow (OPF), no generator reactive-power limit loop (yet), no `.mat` case files.

## System diagram

```mermaid
flowchart LR
  subgraph model["Model (YAML)"]
    M["models/*.yaml<br/>inputs, states, bodies,<br/>outputs, power"]
    C["power case<br/>PYPOWER .py / MATPOWER .m / inline"]
  end
  subgraph core["ferrofire engine core"]
    E["expression parser"]
    S["states: ode (RK4) / toward"]
    B["bodies: 1-D movers,<br/>barriers, bounce"]
    P["AC Newton-Raphson /<br/>DC power flow"]
  end
  subgraph fe["Frontends (pick one)"]
    N["ferrofire run<br/>native bennu provider<br/>libzmq REP + UDP RADIO datagrams"]
    SL["simulinksolver<br/>Simulink shm adapter"]
    PY["pybennu-power-solver<br/>PyPower drop-in"]
  end
  subgraph range["phēnix / SCEPTRE range"]
    BP["stock bennu-simulink-provider"]
    FD["bennu field devices (RTUs)<br/>Modbus / DNP3"]
    SC["OPC / SCADA / HMI / historian"]
  end
  M --> E
  C --> P
  E --> S & B & P
  core --> N & SL & PY
  SL -- "shm + semaphores" --> BP
  BP -- "ZMQ" --> FD
  N -- "UDP multicast (datagram v1)" --> FD
  PY -- "UDP multicast (datagram v1)" --> FD
  FD -- "Modbus / DNP3" --> SC
  SC -. "writes: gates, valves, breakers" .-> FD
```

## Features

| Area | What you get |
|---|---|
| Process models | `states` integrated with RK4 (`ode:`) or a rate-limited approach (`toward:`); `min`/`max` clamps |
| Moving things | `bodies`: 1-D movers with gate `barriers` and end `bounce` (the waterway boat); the `water` blocks (tank, valve, gates, weir, turbine, vessel) on a fluid port kind, as in `models/lock-and-dam.yaml` |
| Expressions | `+ - * / % ^`, comparisons (1/0), `&& \|\|`, `c ? a : b`, `if()`, `min max abs sqrt exp ln pow clamp sign step floor` |
| Power | AC Newton-Raphson and DC power flow, ported from PYPOWER 5.1.19 |
| Power cases | PYPOWER `.py` (literal subset), MATPOWER `.m`, or `inline:` in the model |
| Coupling | `power.drive`: process values set loads, e.g. pump flow sets a bus load in MW |
| Generator Q limits | `power: {enforce_q_lims: true}` holds a PV or slack generator to its `mvar_min`/`mvar_max` (PYPOWER `ENFORCE_Q_LIMS`); off by default, as sceptre runs PyPower |
| Ground-truth page | `ferrofire run --gt-addr 127.0.0.1:8080`: live tag table with value, age and staleness, and `/tags.json`; read-only, off by default (replaces `simulinkgt`) |
| HELICS federate | a `helics:` section in the model makes `ferrofire run` join a HELICS federation: its engine steps on the grants, subscriptions write model inputs, publications carry tags ([docs/helics.md](docs/helics.md), worked example in [bench/helics](bench/helics/README.md)); libhelics is loaded at run time, nothing to link |
| Islands | `deenergize`: every island with an in-service generator stays energized with its own reference, frequency and drifting phase angle, and an open branch between two live islands reads a sync-check angle and slip; islands without a unit read 0 V. Or `fail` (raise `bus-alert`, PyPower behaviour) |
| Tags | Waterway tags and the full PYPOWER/pybennu tag vocabulary (`bus-N.voltage`, `branch-1_F-T.active`, ...) |

## Frontends

| Frontend | How it starts | Protocol | Replaces |
|---|---|---|---|
| Native bennu provider | `ferrofire run model.yaml` | REP on tcp + UDP RADIO/DISH multicast | any bennu provider |
| Simulink adapter | `simulinksolver -tf inf` (or `ferrofire simulink`) | SysV shm + POSIX semaphores to stock `bennu-simulink-provider` | the Simulink solver binary |
| PyPower drop-in | `pybennu-power-solver start -c config.ini` (or `ferrofire pypower`) | same INI, pidfile, logs and ZMQ as pybennu | `pybennu-power-solver` |
| HELICS federate | `ferrofire run model.yaml` with a `helics:` section | HELICS 3 value federate (zmq, tcp, ...) in lock-step with the engine, REP and datagrams as usual | a pybennu HELICS provider process, for value exchange |
| Ground truth monitor | `ferrofire groundtruth -c config.ini start` | the provider's UDP datagrams in, Elasticsearch/OpenSearch `bennu-YYYY.MM.DD` out | `pybennu-groundtruth-monitor` |
| Bundled provider | `ferrofire bundle model.yaml --target aarch64 -o provider`, then `./provider` | one executable with the model appended (checksummed); runs as `ferrofire run`, any subcommand still works | a provider install plus its model files |
| Block-diagram studio | `ferrofire studio --dir models/` | JSON API, live event stream and an MCP server (streamable HTTP at `/mcp`, or `--mcp-stdio`) over a directory of v2 diagrams, and a browser editor with live run at `/` (`make web` builds it, then rebuild ferrofire; `make web-e2e` tests it); see [docs/studio.md](docs/studio.md) | editing a model by hand, or an AI agent doing it blind |

## Transports

Requests (`QUERY=`, `READ=tag`, `WRITE=tag:value`, answered `ACK=...` / `ERR=...`) are ZeroMQ REQ/REP (pure-Rust `zeromq` crate, wire-compatible with stock libzmq clients and servers; the interop tests run a libzmq peer; no libzmq in the binary). Updates (`tag:value,...`,
NUL-terminated) are UDP datagrams in libzmq's RADIO framing, split into whole-point datagrams of at most 1400 bytes, each ending
in `_ff.seq`, `_ff.cyc` and `_ff.t` pseudo-tags. The wire is owned by ferrofire and specified in
[docs/datagram-v1.md](docs/datagram-v1.md) (byte layout, group hash, chunking, loss model, failure behaviour; Wireshark dissector in
`tools/wireshark/`). It is byte-compatible with stock bennu DISH subscribers and bennu-probe, so nothing depends on libzmq's DRAFT
RADIO/DISH API. Defaults: `tcp://0.0.0.0:5555`, `udp://*;239.0.0.1:40000`; the image is `bennu-ferrofire-arm64`.

NNG was evaluated as a second transport and dropped on 2026-11-09: see the
[historical comparison](docs/bench/transport-comparison.md); loss, reordering, fan-out, restart and fault numbers for datagram v1: [docs/bench/datagram-v1-bench.md](docs/bench/datagram-v1-bench.md). Loss is not healed within one period (a cycle of D datagrams is complete with probability (1-p)^D; per-tag staleness p99 is about 2-3 periods at 1 % loss, 3-9 at 5 %), and without IGMP snooping on the switch every port gets the whole stream; see [the refresh and loss model](docs/datagram-v1.md#refresh-and-loss-model). Where multicast is not available use the pull-bridge below.

Where the CPU goes and which optimizations were measured: [docs/profiling.md](docs/profiling.md).

### Per-RTU endpoints

`publish_slices:` in the model YAML (or `--publish-tags ENDPOINT=a,b,c` / `ENDPOINT=@config.xml`, repeatable) publishes named tag
slices to separate endpoints, one RADIO group each; a tag may appear in several slices. `--publish` stays the all-tags endpoint
(used alone when no slice is given).

`publish_full_rate: SECONDS` in the model YAML (or `run --full-rate SECONDS`, which wins) puts the all-tags endpoint on a slower clock: each
publish sends the next 1/N of the tags in snapshot order (N = that period / the publish period), so every tag goes out once per
period and each tick costs the same. Slices, the REP side and the Elasticsearch export still get every publish. Unset: every
publish carries every tag, as before. The ground-truth page and `top` see a tag only when it is sent, so with this set keep
`--gt-stale-after` above the full period or tags flicker `STALE`; the startup tag warning's MB/s assumes no spread (divide by N).

### Pull instead of push (prototype)

Push sends every tag to every subscriber; without multicast N RTUs would cost N copies of the whole tag list.
A `READ` may name several tags, `READ=a,b,c`, and is answered with one `ACK=a:1,b:2,c:3,` (the update format, request order;
an unknown tag fails the whole request with `ERR=Tag 'x' not found`; `READ=tag` is unchanged). The request has no trailing comma:
the stock bennu-simulink-provider takes everything after `READ=` as one tag name and answers a single tag with a bare `ACK=value`, never a batch,
so `probe read`, `diff` and `pull-bridge` read the bare reply and, when a batch gets an `ERR`, ask tag by tag. `ferrofire pull-bridge` runs next to
a field device, asks for just that device's tags once per tick, and republishes the reply on a local endpoint, so a stock
(push-subscribing) bennu field device needs no change:

```
ferrofire pull-bridge --server tcp://provider:5555 --rate 100 \
    --tags-from /etc/sceptre/config.xml --publish udp://127.0.0.1:40000
```

`--tags-from` takes the names of the `<analog>`/`<binary>` points in the config's `<input>` (or give `--tags a,b,c`); `--rate` is
in ms; `--publish` must be the same string as the field device's `<input><endpoint>` (point the device at the loopback endpoint; a stock bennu field device accepts a plain unicast `udp://127.0.0.1:40000`, checked live on the waterway range).
At startup the bridge asks the provider for its tag list (`QUERY`) and exits 1 naming any tag the provider does not have (an
unknown tag would otherwise fail every batch, so nothing would ever be published); tags repeated in the list or config are asked for once.
More than 200 tags are split over several `READ`s, published together as one update. A request that times out is retried once; if
that fails too (or the provider answers `ERR`) nothing is published (the field device keeps its last values, as when a push
provider goes quiet) and the failure is logged with the provider's text, then repeated every 10 s while it lasts. Ticks missed
while a slow request was pending are skipped, not replayed back to back. Writes are untouched: the device still `WRITE`s to the provider.
Numbers: [docs/bench/transport-comparison.md](docs/bench/transport-comparison.md#pull-bridge-prototype-ww-otj11).

## Doctor

`ferrofire doctor [--server tcp://127.0.0.1:5555] [--listen udp://*;239.0.0.1:40000] [--seconds 3] [--json]` checks a range's plumbing
and prints a fix under every problem; exit status 1 if any check fails. It asks the provider's REP socket for its tags, listens on the
publish endpoint for `--seconds`, and reports: `provider` (QUERY answers), `multicast join`, `group` (the id the endpoint string hashes
to; the provider must be given the same string), `datagrams` arriving, `seq gaps` (loss from the `_ff.seq` run), `bystanders` (datagrams
for other groups reaching the socket: a switch flooding multicast, so IGMP snooping or a querier is missing), `clock skew` (this host
against the provider's `_ff.t`, warned past 1 s) and `stale tags` (the stale quality of [datagram v1](docs/datagram-v1.md), judged
within the listening window). The provider exposes no ERR/drop counters, so none are read.

## Top

`ferrofire top` opens a live screen instead of log lines: a table of tags with value, age, `good`/`STALE`, and a short trend bar, over a log pane.
A value that just changed is bold yellow for a second. Keys: `/` filter (substring, or a glob with `*` `?`), `s` sort (name, oldest first, stale first),
`p` pause (the screen freezes, data keeps arriving), `l` log level shown, `q` quit. Three sources:

- **A local process** (default): `ferrofire top [--pid N | --name run]`. It uses the control socket of `ferrofire log` (same discovery and permissions): the `top`
  command streams the tags that changed since the last frame, at most 4 frames a second however fast the process publishes (800 tags at 100 Hz is about 4 small
  frames a second), and a `tail` connection fills the log pane. Only `ferrofire run` holds tag values; `pull-bridge`, `pypower` and `simulink` give the log pane only.
- **Datagrams from any host**: `ferrofire top --stream 'udp://239.0.0.1:40000' [--server tcp://provider:5555] [--tags a,b*]` joins the publish endpoint like `probe watch`
  (tags come from `--tags` or the provider's QUERY).
- **A recording**: `ferrofire top --replay run.csv [--speed 4]` plays back a `probe record` CSV at its recorded pace. A cell the recording marks stale is not replayed, so the tag goes
  stale on the viewer's clock.

`--stale-after SECONDS` (default 2) is how long without an update makes a tag stale, the same for every source. `--once` prints the table and exits (`tag=value age=1.2s ok|STALE`,
or with `--json` one object per line), for scripts; with `--filter` it prints only the matches. On `--stream`, `--once` fails with an error rather than printing STALE rows when no value ever arrives (a silent stream has no values to show):
"provider unreachable" after about 4 s if the provider cannot confirm `--tags`, "no tags within 5s" if the stream stays silent.

## Ground-truth page

`simulinkgt` (a closed Go binary that served the Simulink solver's ground truth on `:8080`) is replaced by a page the provider itself serves.
It is off unless asked for:

    ferrofire run model.yaml --gt-addr 0.0.0.0:8080 [--gt-stale-after 2]
    simulinksolver --model model.yaml --gt-addr :8080      # the install name takes the same address

`GET /` is a small HTML table (one row per published tag: value, age in seconds, `STALE` once the age reaches `--gt-stale-after`, default 2 s; it
refreshes itself every 2 s). `GET /tags.json` is `{"stale_after":2,"tags":[{"tag":"lock.height","value":5.0,"age":0.012,"stale":false},...]}`
(a value that is not a number is `null`). Anything but GET is refused with 405. The page only reads the table `ferrofire top` already keeps
(one lock per publish cycle, copied and released before anything is rendered or written), so a slow or silent client cannot hold up the
engine tick: each connection has its own thread and 2 s timeouts, and at most 16 are served at once. It has no authentication; bind it to a
management address, not a routable one. The tag names are the provider's, so on a power-flow model it lists the `bus-N.voltage` family too.

## Probe

`ferrofire probe` is the operator's view of a provider (the bennu-probe equivalent). `--server` (default `tcp://127.0.0.1:5555`),
`--json` (one JSON object per line) and `--timeout-ms` go before or after the subcommand.

```
ferrofire probe query                          # the tag list
ferrofire probe read lock.height,lowergate.open
ferrofire probe write lowervalve.open=1 --confirm
ferrofire probe watch --listen 'udp://*;239.0.0.1:40000' [--tags a,b] [--stale-after 3]
ferrofire probe record --out run.csv [--tags a,b*] [--duration 60] [--listen ...] [--stale-after 3]
ferrofire probe diff --map rtus.yaml [--tolerance 0.01] [--cycles 1] [--every 1]
ferrofire probe play inject.yaml [--confirm] [--dry-run] [--keep-going] [--model m.yaml]
```

`diff` polls each RTU over Modbus/TCP and compares it with the provider's `READ`, to catch a tampered RTU, a man in the middle or a wrong
register map. The map is YAML, one entry per RTU, with the keys of bennu's `<modbus-server>` config:

```yaml
rtu-1:
  endpoint: 10.0.0.5:502
  unit: 0
  points:
    - {tag: lowerwater.height, kind: holding-register, address: 1, min: 0, max: 1000}   # scaled over [min,max] as the field device does
    - {tag: lowervalve.open, kind: coil, address: 0}
```

Each RTU gets one TCP connection, opened on its first read and reused for every read of every cycle (stock bennu opens and closes one per
read and leaks fds, ww-1p6); a failed read closes it and the next one reconnects. A point differs when the two values are more than
`--tolerance` (a fraction of `max - min`, default 0.01; coils span 1) apart. Only differences are printed, as `t=<unix> rtu=.. tag=.. reg=<kind>:<address> modbus=..
provider=.. delta=..` (or `--json`), and an RTU that cannot be read prints `error=..` for its first failing point that cycle. `--cycles N`
runs N comparisons `--every` seconds apart (default 1; `0` runs until SIGINT/SIGTERM, the blue-team monitor). It exits 1 if anything was
printed. Register maps read from `config.xml` or sceptre's `reg_addrs` are not loaded yet; write the YAML.

`play` runs a script of timed writes (exercise injects): a YAML list of steps, each `at` seconds after the start (default 0, never
earlier than the step before) with a `write: tag=val[,tag=val]` (globs as in `write`) and an optional `wait_for: "tag >= 3"` (`>= <= == != > <`,
a number or `true`/`false`) that holds the step until the tag satisfies it (polled every 200 ms, fails after 60 s):

```yaml
- at: 0
  write: lowervalve.open=1
- at: 30
  wait_for: lowerwater.height >= 4
  write: lowervalve.open=0
```

It asks `[y/N]` once for the whole script unless `--confirm`, and every write prints the same audit line as `write`. The first step that
fails (an `ERR=` from the provider, a `wait_for` that times out) stops the run; `--keep-going` plays on and exits non-zero at the end.
`--dry-run` prints `dry run, at <t>s [once <cond>] would send WRITE=...` per step and sends nothing; `--model` checks every step first.

`record` listens like `watch` and writes a CSV with one row per publish cycle: `cycle,t,<tag>,<tag>_stale,..` (`t` is seconds since the
first datagram, `_stale` is 1 once a tag missed `--stale-after` cycles, cells are empty until a tag has a value). It stops after `--duration`
seconds or on SIGINT/SIGTERM, and a rejected datagram adds nothing. To replay a recording into an offline model, turn each change of a
value into a `check --write tag=value@t`:

```
awk -F, 'NR==1{for(i=3;i<=NF;i++)h[i]=$i;next}{for(i=3;i<=NF;i++)if(h[i]!~/_stale$/&&$i!=""&&$i!=p[i]){print "--write";print h[i]"="$i"@"$2;p[i]=$i}}' run.csv |
  xargs ferrofire check models/waterway.yaml --steps 400
```

`read`, `write` and `watch`/`record --tags` accept globs (`*`, `?`) expanded against the provider's QUERY: `read 'bus-*.voltage'`,
`write --confirm 'valve-*.open=0'` (the value goes to every match). A glob that matches nothing is an error; plain names are
left to the provider (and its `did you mean`). Every QUERY probe makes is cached in `$XDG_CACHE_HOME/ferrofire/tags` (the last
provider queried), and `ferrofire completions bash|zsh|fish` completes tag names from it after `probe read|write|watch`.

`read` and `write` surface the provider's `did you mean` errors. A request that times out is retried once (a write is not).
`write` asks `[y/N]` on stdin unless `--confirm`, and prints one audit line on stderr whether the provider accepted it or not:
`audit: write t=<unix ms> by=<user>@pid<N> server=<endpoint> points=a=1 result=ACK`.
`write --dry-run` prints `dry run, would send WRITE=...` and sends nothing (no question, no audit line). `write --model m.yaml` first checks
each value against the model: a binary tag takes `true`/`false`/`0`/`1`, an analog tag a number, and an analog input declared with
`min:`/`max:` must be inside them; the error names the limit. The provider enforces the same rules itself and answers
`ERR=Tag 'sp' value 11 is above its max 10`, so a probe without `--model` is still safe.
`watch`, `record`, `doctor` and `top --stream` bind the group's port with SO_REUSEADDR/SO_REUSEPORT, so they run on a host where a stock device already listens on it.
`watch` decodes datagram v1 and prints a line whenever a tag's value or stale flag changes: `lock.height=4.2 age=0 ok gaps=0`.
`age` is in publish periods (how far the tag is behind the newest `_ff.cyc`), `STALE` appears after `--stale-after` missed periods
(the value is held, not live; a silent stream ages by the clock, one measured publish period at a time, so the line still comes), `gaps` counts datagrams missing from the `_ff.seq` run. With no `--tags` it watches every tag
the provider has (`QUERY`). Limit: it binds the publish port without `SO_REUSEADDR`, so it cannot run on a host where another
subscriber already holds that port.

## Ground truth in Elasticsearch / OpenSearch

`ferrofire groundtruth` replaces pybennu's `groundtruth_monitor` (same `config.ini` section and filter, same documents, `bennu-YYYY.MM.DD`),
and the provider can export its tags directly (`[elastic]` in `config.ini`, `ferrofire run --config`) in the document shape and with the
index template of pybennu's `elastic.py`, so a SCORCH `providerdata` check passes unchanged. Elasticsearch 8 and OpenSearch 2, plain HTTP or
TLS, basic auth or API key. Writes never slow the engine tick: a bounded queue drops the oldest and counts, failures retry with backoff.
Fixes against stock: UTC index day, the alert/batch limit no longer drops the rest of a message, a failed push is retried instead of lost (up to the queue bound). See
[docs/ground-truth-elastic.md](docs/ground-truth-elastic.md).

```ini
[power-groundtruth-monitor]
publish-endpoint = udp://239.0.0.1:40000
elasticsearch-ip = https://es.example:9200
elasticsearch-api-key = <encoded key>
elasticsearch-ca-file = /etc/ssl/es-ca.pem
```

    ferrofire groundtruth -d -c config.ini start

## Knowing ahead of time

`ferrofire bench MODEL.yaml [--dt S] [--seconds N] [--json]` times the engine's whole tick (writes, step, snapshot,
format, chunk, send to a loopback sink) with no sleeping, once per event class: `cold` (the first tick), `steady`
(`seconds / dt` ticks), `toggle` (each writable binary tag flipped and back), `step` (each writable analog moved 10%
and back), `swing` (every writable analog together, 10 ticks and back) and `loads` (every second writable binary
tag named `load*` switched off together for 10 ticks and back, the large load swing). A class with nothing to write is left out;
tags a wire drives are listed under `refused writes`. It prints p50, p99 and max per class, the datagram size and the
largest lag a real-time engine would have built up, and exits 1 unless **max < 50% of dt, p99 < 25% of dt and no
non-converged step outside cold start**. Run it on the machine the range will run on: the report names the host.
A model with `publish_full_rate` or `publish_slices` is benched as `run` publishes it (the full set spread, the slices every tick).

`ferrofire check MODEL.yaml [--steps N] [--dt S]` also predicts a feeder model's worst tick on the host, before anything runs:
it times one refactor, one solver iteration, one derive and one publish tick (the slices and one full-set share) and prints
`Info: predicted worst tick X ms (P% of dt D)`, plus a `Warn:` above 25% of dt. The worst tick is `refactor + 20 * iteration +
derive + publish`: a typical busy tick, not an upper bound (it leaves out a dead-section search and restamps), so it can sit below the
measured worst; `ferrofire bench` measures that.

### The IEEE 8500 feeder

`power: {feeder: PATH}` (exclusive with `case` and `inline`; none of `islands`, `dc_fallback`, `enforce_q_lims`, `ramp`,
`tags` applies) runs an unbalanced distribution feeder exported by `tools/dss-export` (OpenDSS, authoring time only) in
pybennu's OpenDSS tag names. `models/ieee8500.yaml` is the IEEE 8500: dt 50 ms, slices every step, the full set of
367,921 tags (pybennu's 367,792 numeric fields plus 129 switch `active_p*` tags) spread over 2 s. `ferrofire bundle` carries the feeder file like a case file.
`ferrofire run` serves and publishes four health tags after the model's own (READ only; a model that names a `ferrofire.*`
tag is refused unless `--no-health-tags`): `ferrofire.overruns` (ticks that took longer than `dt`), `ferrofire.lag_ms` (how far behind its due time the
last tick ended), `ferrofire.worst_tick_ms` (the slowest tick so far) and `ferrofire.converged` (whether the last solve
converged). `--no-health-tags` leaves the four out, so the tag set is the model's alone. It does not silence the operator log:
the engine still prints `Warn: tick took X ms (dt D ms); N late ticks, lag L ms` for a late tick, at most once per 10 s, because
that line is a log line, not a tag.

The bench has no class yet for a few hundred simulated seconds with controls acting (regulators, capacitors, switches moving
under their controls); that comes with the controls, phase 5 (bead ferrofire-1ij.11).

`make ieee8500` (manual, not CI) runs the 8500 tests, `check` and `bench` and writes
[the report](docs/bench/results/ieee8500-feeder.md) beside bennu's [baseline](docs/bench/results/ieee8500-baseline.md);
the 8500 data is fetched by `bench/ieee8500/fetch.sh`, never committed.

## Quick start

- The compiler is pinned in `rust-toolchain.toml` (exact version, with `rust-version` in `Cargo.toml` and `docker/Dockerfile` kept in step; `tests/toolchain.rs` checks it). To bump: change all three, then `docker build -t ff-rust:22.04 docker`.
- Requirements: Docker. Cargo is **not** needed on the host.
- `make test`: builds the `ff-rust:22.04` container and runs every unit and integration test.
- `make golden`: generates PYPOWER 5.1.19 reference results into `target/golden` (needs `uv`; never committed). `make test` runs it first.
- `make linux`: builds glibc aarch64 binaries into `dist/ferrofire` and `dist/simulinksolver`.
- `PLATFORM=linux/amd64 ./build-linux.sh`: the same for x86-64, into `dist/linux-amd64/` (the arm64 `dist/` is untouched). It uses its own image `ff-rust:22.04-amd64` and target dir `target-linux-amd64`, so arm64 and amd64 artifacts never mix. On an Apple-silicon Mac Docker emulates amd64: measured 4m42s cold with cargo's default jobs (image build 2m50s, release build 1m48s); later runs reuse the cached image and target dir. `CARGO_BUILD_JOBS=n` is passed through if set. Check: `docker run --rm --platform linux/amd64 -v $PWD/dist/linux-amd64:/d ubuntu:22.04 /d/ferrofire --version`.
- amd64 guest overlay: `PLATFORM=linux/amd64 deploy/build-overlay.sh` installs `dist/linux-amd64/ferrofire` into `deploy/overlays/ferrofire-amd64/` (the default arm64 run is unchanged and writes `deploy/overlays/ferrofire/`; any other PLATFORM is refused). The Buildroot image (`image/build.sh`) is arm64 only (aarch64 defconfig, kernel and grub-efi) and refuses `PLATFORM=linux/amd64`; `image/board/ferrofire-rtu/post-build.sh` takes `FERROFIRE_BIN` (default `dist/ferrofire`) for a future x86-64 defconfig.
- Run a model offline and print a snapshot:

```
ferrofire check models/waterway.yaml --steps 400 --write uppervalve.open=1@2
ferrofire check models/pump-station.yaml --steps 600 --write pump.run=true@0 --write 'branch-1_2-3.active=false@30'
```

- Serve a model to a range: `ferrofire run models/waterway.yaml --server tcp://0.0.0.0:5555 --publish 'udp://*;239.0.0.1:40000'`
- Every subcommand has `--help` (clap); a mistyped subcommand or flag gets a "did you mean" suggestion, and a malformed command line exits 2. `ferrofire completions bash|zsh|fish|elvish|powershell` prints a completion script, e.g. `ferrofire completions bash > /etc/bash_completion.d/ferrofire`. `simulink` and `log` pass their arguments through unparsed (simulink ignores the legacy solver flags such as `-tf inf`).
- Logging uses `tracing` (`src/trace.rs`): lines are `Warn: text` / `Info: text` on stderr, info and up, as before (warns that can repeat stay rate-limited). The level and the destination (stderr or a file) are reload-able while the process runs (`trace::set_level`, `trace::set_output`).
- `ferrofire log` switches logging on a running `run`, `pull-bridge`, `pypower` or `simulink` with no restart: each opens a private control socket (`<name>-<pid>.sock`, mode 0600, in `/run/ferrofire`, else `$XDG_RUNTIME_DIR/ferrofire`, else `/tmp/ferrofire-<uid>`; `$FERROFIRE_RUN_DIR` overrides; never on the network).
  `ferrofire log [--pid N | --name NAME] status | on [--file PATH] [--level L] [--max-size 50M] [--keep 3] | off | level L [--for 10m] | tail [--level L]`.
  The process is found automatically when only one is running. Files rotate at the size cap (default 50M, 3 kept). `level debug --for 10m` reverts by itself. `tail` streams live lines with no file (it can narrow the process level, not widen it).
  Idempotent: `on` for the file already in use says `already logging to <path>` and touches nothing; `on --file OTHER` closes the old file; `off` when off says `already off`. Every command prints `ferrofire <name> (pid N): logging to <abs path | stderr>, level L`.

## Model format (short)

```yaml
version: 1
dt: 0.05
inputs:
  uppervalve.open: {type: analog, bool: true, default: 0}
states:
  lock.height:
    toward: {target: "uppervalve.open ? 15 : 5", rate: 0.5}   # fill to 15 while the upper valve is open
    init: 5
outputs:
  lock.height: {type: analog}
```

- Optional `units: m3/s` on an input, state or output is documentation only; `ferrofire explain MODEL.YAML TAG` prints it with the tag's kind (param, input, state, body, output, power tag), type, defining expression (`ode`, `toward`, `expr`, `drive`, or "AC power flow"), `default`/`init`, `min`/`max`, what it `depends on` and what it is `used by`. Offline, nothing is stepped; an unknown tag gets a "did you mean". Power tags get units from their field name (`MW`, `MVAr`, `pu`, `deg`, `kV`).
- `power:` options: `case` / `inline` / `feeder` (one of them), `islands: fail|deenergize`, `dc_fallback`, `drive`, and `enforce_q_lims: true`. With it a generator whose reactive output leaves `[mvar_min, mvar_max]` is held at the limit (its bus becomes PQ for that solve, the voltage deviates to suit) and the flow is re-run until none violates, as PYPOWER's `ENFORCE_Q_LIMS = 1`; if the slack generator is held, the first PV bus becomes the slack and angles are shifted back to the original slack. If every PV and slack generator violates, the solve reports no solution (`bus-alert`). A system with several slacks cannot hold one (an error, as in PYPOWER). The default is off because sceptre's PyPower runs without it; writing `generator-N_bus-M.mvar_max` changes the limit live.
- `hardware:` is a list of Modbus TCP devices the model exchanges values with (hardware in the loop): `name`, `endpoint` (`host:port`), `unit_id` (1), `period_ms` (20: how often the device is polled), `timeout_ms` (200: a request not answered in time marks the device down), `watchdog` (false: rewrite every output at least every 250 ms, for a device with its own watchdog) and `points`, keyed by name. A point has `address`, `table` (`holding`, `input`, `coil`, `discrete`; default `holding`), `type` (`bit`, `u16`, `i16`, `u32`, `i32`, `f32`; default `u16`, `bit` on a coil or discrete input), `order` (`big` or `little` word first for a 32-bit type; default `big`, LabJack's), `dir` (`in`, device to model, the default; or `out`), `initial` (an `in` point before the first answered poll; 0), `safe` (an `out` point's value on a clean stop and on disarm; 0) and, for an `out` point, `expr`. Each point is a model symbol `device.point`, and `device.ok` (1 while the last poll was answered) and `device.age_ms` are too, so an expression or an output can use them. An I/O thread per device does the Modbus; a step only reads the latest inputs and hands over the latest outputs, so a silent or dead device never slows it: `ok` goes 0 after `timeout_ms`, inputs hold, the thread reconnects after 1, 2, 4 ... 30 s and writes every output again. A NaN, infinite or out-of-range output value is not written (the last good one stays; one WARN names the point). Devices are driven only by `ferrofire run` (add `--no-hardware` to leave them all alone) and never by `check`, `explain` or a test that did not ask; until enabled, inputs read `initial` and `ok` reads 0. Part 1 of the bridge (the field device polling a LabJack) is in `docs/hil.md`.
- Full examples: `models/waterway.yaml`, `models/pump-station.yaml`.
- Full design: `docs/provider-spec.md` in the [range repo](https://github.com/adamsrnmsu) and `docs/field-device-spec.md` here.

## SCEPTRE integration today

- **Simulink branch:** inject ferrofire as `simulinksolver` with `simulator: Simulink`. Works with stock bennu, no app changes.
- **PyPower branch:** install as `pybennu-power-solver` (`deploy/`). `simulator: PyPower` scenarios run unchanged.
- **Native type:** a new `simulator:` type in sceptre-phenix-apps is planned (phase 5).

## Testing

How each component and protocol is tested, against what, and where the gaps are: [docs/testing.md](docs/testing.md).

- Unit tests: expression parser, model loading, shm contract, wire framing, group hash.
- Waterway: trace-equality golden (`tests/golden/waterway_trace.csv`) and a full boat transit with the RTU logic.
- Power: matches PYPOWER 5.1.19 on case9, 14, 30, 57, 118 and 300 (goldens generated at test time).
- Properties: per-bus power balance, barrier behaviour, write latching, a tank against its closed form.
- Conformance (in a VM with `bennu:arm64`): `ipc-test.sh`, `tests/conformance.sh`, `tests/pypower-conformance.sh`.
- Elasticsearch/OpenSearch: `tests/elastic.rs` (fake server), and `make conformance PROTO=elastic` against real Elasticsearch 8, OpenSearch 2 and a secured Elasticsearch, the stock `groundtruth_monitor` as differential oracle and the SCORCH `providerdata` check ([notes](docs/ground-truth-elastic.md)).
- Binaries: `tests/cli.rs` drives `ferrofire run` (REP, UDP, SIGTERM) and `check`; `tests/simulink.rs` drives `simulinksolver` against real SysV shm, POSIX semaphores and the updates FIFO.
- `make check` runs the [ub-mode](https://github.com/unclebob/ub-mode) gates, all in the container: `cargo fmt --check`, `clippy -D warnings`, the tests, then
  - `make crap` ([crapper](https://github.com/unclebob/crapper)): every function CRAP < 10 (`--threshold 9.99`);
  - `make deny` ([cargo-deny](https://github.com/EmbarkStudios/cargo-deny), `deny.toml`): licence allowlist, RustSec advisories, yanked crates, wildcard deps, crate sources. Needs network for the advisory db.
  - `make dry` ([dryer](https://github.com/unclebob/dryer)): no duplicate candidate scoring 0.8 or more.
- Output snapshots: [insta](https://insta.rs) files in `tests/snapshots/` pin the text and `--json` output of probe, doctor, explain, log and top `--once` (`tests/snapshots.rs`, `tests/log.rs`). A format change fails the test; review the diff and accept with `INSTA_UPDATE=always make test` (or `cargo insta review`).
- `make mutate` ([mutator](https://github.com/unclebob/mutator)): mutation testing, slow (each mutant reruns the suite), so it is not part of `make check`. Exit 3 means a mutant survived. Each test run is `cargo test` under `timeout` (`MUTATE_TIMEOUT`, 1200 s), so a stalled test binary cannot hang the run; for the files you changed: `$IN mutator --test-command 'timeout -k 10 1200 cargo test' <files>`.
- `make fuzz-smoke` ([cargo-fuzz](https://github.com/rust-fuzz/cargo-fuzz), `fuzz/`, nightly toolchain in the container): four libFuzzer targets, `request` (the REP handler), `datagram` (`Receiver::accept`), `expr` (the expression parser) and `model` (YAML load), 10 s each (`FUZZ_SECS=60` for longer). CI runs it after `make check`. `make fuzz T=expr` runs one until stopped. A crash is written to `fuzz/artifacts/<target>/`; turn each into a regression test in `tests/robust.rs` before fixing it.
- Numbers before and after the quality pass: [docs/quality.md](docs/quality.md). CI runs `make check` on every push.

## Releases

- **Cutting a version:** [Releasaurus](https://releasaurus.rgon.io) keeps a release PR open on `main` (CalVer: the next version is the release date, `vYYYY.M.D` unpadded because Cargo needs semver; changelog from the conventional commits; `Cargo.toml` bump; one release per day). Merging it tags `vYYYY.M.D`, publishes the GitHub Release and attaches the binaries. Nothing else cuts a version.
- **Binaries:** the [Releases page](https://github.com/adamsrnmsu/ferrofire/releases) has, for `x86_64` and `aarch64`, a `-linux-musl` and a `-linux-gnu` archive (`ferrofire-<version>-x86_64-linux-musl.tar.gz`, `ferrofire-<version>-x86_64-linux-gnu.tar.gz`, and the same for `aarch64`; each holds the binary, README, LICENSE, NOTICE) plus one native Apple Silicon archive, `ferrofire-<version>-aarch64-macos.tar.gz`, and `SHA256SUMS`. The binary has the studio editor built in: the release run builds `studio/web` first and checks that `ferrofire studio` serves the editor, not the "no editor" notice.
- **Which archive:**
  - `musl`: fully static, runs on any Linux of that CPU with no libc. It cannot do `simulink` mode against a glibc bennu provider (musl's POSIX shared-memory and semaphore layout differs).
  - `gnu`: dynamically linked against glibc only, built for glibc 2.17, so it runs on glibc >= 2.17 (CentOS 7, Debian 9, Ubuntu 16.04 and newer). Use it for `simulink` mode with the stock bennu simulink provider.
  - `aarch64-macos`: a native Apple Silicon build for running `ferrofire studio` (and the rest of the CLI) on a Mac without a container: `./ferrofire studio --dir models`, then open http://127.0.0.1:7654. It links only macOS system libraries and is ad-hoc signed, not notarized: a copy downloaded with a browser is quarantined by Gatekeeper, so clear it with `xattr -d com.apple.quarantine ferrofire` (a `gh release download` or `curl` download is not quarantined). `simulink` mode needs the Linux bennu provider, so use a Linux archive for that on a range.
- **`nightly`:** a prerelease rebuilt every Monday (or by hand) from `main` HEAD. It is an **untested** build of that commit, not a version; the release title names the commit. Use a `vYYYY.M.D` release for anything that matters.
- **Verify:** download the archive and `SHA256SUMS` into one directory and run `sha256sum --ignore-missing -c SHA256SUMS` (on a Mac, `shasum -a 256 --ignore-missing -c SHA256SUMS`) (it lists every archive in the release; `--ignore-missing` skips the ones you did not download).
- **Runs on:** `musl`: any Linux kernel with the matching CPU (no libc needed); aarch64 was run (`--version`, `check --help`) on CentOS 7 (glibc 2.17), Debian 9, Ubuntu 16.04, Alpine and BusyBox. `gnu`: needs glibc >= 2.17 (CI checks that no symbol newer than `GLIBC_2.17` is required); `--version` was run on CentOS 7, Debian 9 and Ubuntu 16.04 for both arches (x86_64 under emulation). Both x86_64 builds are smoke-tested (`--version`) on every release run by CI.
- **`simulinksolver`:** not a separate download; it is `ferrofire` run under that name (`ln -s ferrofire simulinksolver`). Use the `gnu` archive (or `make linux`) for `simulink` mode on a range.

## Status

- Done: phase 0 (engine, waterway model), 1 (power flow), 2 (native provider), 3 (PyPower drop-in).
- Next: phase 4 (pump station with power in a live range), phase 5 (upstream sceptre-phenix-apps type).
- Then: the remaining protocols of the Rust drop-in for `bennu-field-deviced` (`ferrofire field-device`; spec in `docs/field-device-spec.md`).

## Known differences from stock

- After a `WRITE`, stock PyPower turns every non-slack bus into PQ; ferrofire keeps generator buses PV.
- Load and shunt writes change the solve in ferrofire; in stock PyPower they do not.
- Initial values match stock to 1e-10.
- `ferrofire groundtruth` indexes in UTC, keeps the points around an alert/batch point and skips the datagram trailer; the stock monitor does none of these ([list](docs/ground-truth-elastic.md#differences-from-the-stock-script)).

## Licence

- MIT, Copyright (c) 2026 Ryan Adams.
- Ported PYPOWER code (`src/power/pf.rs`, `src/power/case.rs`) keeps PYPOWER's BSD-3 notice (PSERC); see `NOTICE`.
- No MATPOWER case files are shipped: their licence excludes them.
- bennu/pybennu are GPL-3. ferrofire matches their wire formats and behaviour only; no bennu code is translated.
