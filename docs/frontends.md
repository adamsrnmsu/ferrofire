# Frontends and the SCEPTRE range

One engine, several ways to start it. Pick the one that matches what the range already runs.

| Frontend | How it starts | Protocol | Replaces |
|---|---|---|---|
| Native bennu provider | `ferrofire run model.yaml` | REP on tcp + UDP RADIO/DISH multicast | any bennu provider |
| Simulink adapter | `simulinksolver -tf inf` (or `ferrofire simulink`) | SysV shm + POSIX semaphores to stock `bennu-simulink-provider` | the Simulink solver binary |
| PyPower drop-in | `pybennu-power-solver start -c config.ini` (or `ferrofire pypower`) | same INI, pidfile, logs and ZMQ as pybennu | `pybennu-power-solver` |
| HELICS federate | `ferrofire run model.yaml` with a `helics:` section | HELICS 3 combination federate (values, endpoints, filters; zmq, tcp, ...) in lock-step with the engine, REP and datagrams as usual | a pybennu HELICS provider process, for value exchange |
| Ground truth monitor | `ferrofire groundtruth -c config.ini start` | the provider's UDP datagrams in, Elasticsearch/OpenSearch `bennu-YYYY.MM.DD` out | `pybennu-groundtruth-monitor` |
| Bundled provider | `ferrofire bundle model.yaml --target aarch64 -o provider`, then `./provider` | one executable with the model appended (checksummed); runs as `ferrofire run`, any subcommand still works | a provider install plus its model files |

`ferrofire pypower` takes these flags. `ferrofire groundtruth` takes the first three, see [Ground truth in Elasticsearch](ground-truth-elastic.md).

| Flag | Meaning |
|---|---|
| `-c`, `--config-file` | The INI file. The default is `/etc/sceptre/config.ini`, and `/etc/sceptre/<env>.ini` for `groundtruth` |
| `-e`, `--env` | The environment name. The default is `pybennu`, and `bennu` for `groundtruth` |
| `-d`, `--daemonize` | Run in the background |
| `-v`, `--debug` | Debug logging |

The block-diagram editor is a separate frontend, documented in [Studio](studio.md).

## Requests and updates

**Requests** (`QUERY=`, `READ=tag`, `WRITE=tag:value`, answered `ACK=...` or `ERR=...`) are ZeroMQ REQ/REP. ferrofire uses the pure-Rust `zeromq` crate, which is wire-compatible with stock libzmq clients and servers. The interop tests run a libzmq peer; the binary has no libzmq in it. A `READ` may name several tags: see the [pull-bridge](pull-bridge.md).

**Updates** (`tag:value,...`) are UDP datagrams in libzmq's RADIO framing. A cycle is split into whole-point datagrams of at most 1400 bytes, each ending in `_ff.seq`, `_ff.cyc` and `_ff.t` pseudo-tags (and `_ff.pt` and `_ff.back` with `run --rewind`). The wire is specified in [datagram v1](datagram-v1.md) (byte layout, group hash, chunking, loss model, failure behaviour). There is a Wireshark dissector in [`tools/wireshark/`](https://github.com/adamsrnmsu/ferrofire/tree/main/tools/wireshark). Stock bennu DISH subscribers and `bennu-probe` read it unchanged, so nothing depends on libzmq's DRAFT RADIO/DISH API.

To measure latency, start the provider with `ferrofire run --stamp-writes`. It prints one `Applied:` line for each accepted write: when the write was applied, and when the step that solved it finished (Unix time in nanoseconds).

Defaults: `tcp://0.0.0.0:5555` for requests and `udp://*;239.0.0.1:40000` for updates. The [ports table](quickstart.md#default-ports-and-addresses) lists them all. Where multicast is not available, use the [pull-bridge](pull-bridge.md).

## SCEPTRE integration today

- **Simulink branch:** inject ferrofire as `simulinksolver` with `simulator: Simulink`. Works with stock bennu, no app changes.
- **PyPower branch:** install as `pybennu-power-solver` (`infra/deploy/`). `simulator: PyPower` scenarios run unchanged.
- **Native type:** the native provider (`ferrofire run`) runs on the waterway range today. sceptre-phenix-apps has a `simulator: Ferrofire` type that takes a `model:` file.

## Ground truth in Elasticsearch

See [Ground truth in Elasticsearch](ground-truth-elastic.md).
