# Field-device microbench (ww-1df.41)

ferrofire `field-device` vs stock bennu `bennu-field-deviced` (v2026.11.03, image `ffc-stock-2026.11.03:22.04`, the current one; bennu 6.0.0 = the phenix-waterway-range overlay image `ffc-stock:22.04`, before upstream 91fd137, is kept as the historical series) with **no real provider**: one scripted
provider process stands in for everything around the device, so only the device differs. Report: [docs/bench/field-device.md](../../../docs/bench/field-device.md); raw: `docs/bench/results/fdmicro/`.

```
make bench-fdmicro                                  # = python3 qa/bench/fdmicro/run.py: builds ferrofire and the harness in ff-rust, runs the whole matrix (about 2 h), finished runs are skipped
REPS=1 PROFILES=S PROTOS=mb OUTDIR=target-bench/fdmicro/smoke SECS=2 FLIPS=10 python3 qa/bench/fdmicro/run.py     # a smoke run into a scratch dir
make charts                                         # docs/bench/field-device.md and docs/img/charts/12*.svg from the raw files (uv + matplotlib)
```

Needs the images `ff-rust:22.04` and a stock image (`ffc-stock:22.04`, `qa/bench/Dockerfile.stock`, or `ffc-stock-2026.11.03:22.04`, `qa/bench/stock_image.sh`; `STOCK_IMAGE` / `STOCK_VERSION` pick it, files of a non-6.0.0 stock are named `stock-v<version>_...`) on the **default** docker daemon. `run.py` builds ferrofire (in the build volume, `tools/target-volume.sh`) and the harness itself unless `NOBUILD=1`.
cargo runs with `CARGO_BUILD_JOBS=2 CARGO_INCREMENTAL=0`; never start it next to another heavy container. Env knobs are listed at the top of `run.py`.

`run.py` builds with `--locked`. After a ferrofire release or a dependency change the build stops and says so: run
`cargo update --workspace` in this folder and commit `Cargo.lock`.

## Parts

- `gen.py`: the configs. Per profile (S 15 tags, M 800, L 8112) one `<P>-mb.xml` (modbus-server) and one `<P>-dnp3.xml` (dnp3-server), **the same file for both devices**, plus `<P>.json` (the tag layout the harness reads).
  Same stream endpoint `udp://*;239.0.0.1:40000`, same provider endpoint `tcp://provider:5555`, `cycle-time` 50 ms. Input tags: `probe` (binary, DI 0, flipped on a schedule), counters `cnt0..` (analog, input registers
  30000+, range 0..65535 so the register is the integer the provider sent), then a quarter binary (discrete inputs) and three quarters analog (input registers, range 0..1000). Outputs: 4 coils and 2 holding registers to the REP.
- `src/main.rs` (`fdmicro`, a standalone crate like `qa/bench/control`): the scripted provider and every client, one process and one clock (CLOCK_MONOTONIC).
  - Provider thread: RADIO-framed datagrams at a fixed rate, the whole tag set every cycle in 1 400-byte chunks (ferrofire datagram v1 framing: whole points, `_ff.seq/_ff.cyc/_ff.t` trailer, NUL; stock bennu ignores the trailer pseudo-tags and accepts the NUL).
    Analog values change every cycle. **Every datagram starts with a counter point `cntK:<cycle>`** (K = the datagram's index in its cycle): a counter that skips a number is a chunk whose value was never visible. The probe flips on a
    jittered schedule (`every` to `2 * every` cycles apart, so it never lines up with the device's 50 ms cycle or stock's 1 s refresh) and the send instant of the datagram that carries each flip is recorded.
  - REP thread: ferrofire's `transport::serve` (zeromq crate), every `WRITE=` answered `ACK=` at once, arrival stamped inside the handler.
  - Clients: Modbus/TCP (`qa/bench/control/src/modbus.rs`, shared by `#[path]`) and a DNP3 master (ferrofire's own link layer encoder, class-0 READ g60v1, no confirm).
  - Device cpu/RSS/UDP counters: the harness container runs with `--pid container:<device>`, so it reads `/proc/<pid>/stat`, `status` and `net/snmp` (UDP `InDatagrams`, `RcvbufErrors`) of the device itself.
- `run.py`: one fresh device container (alias `rtu`) and one harness container (alias `provider`) per (rep, profile, protocol, stack); the two stacks run one after the other, who goes first alternating with the rep.

## Phases (per run)

Modbus (`-mb`): idle (10 s, no stream), stream only (10 s), **stream-to-register** (tight FC2 poll of the probe bit, about 100 flips; S also at 1 and 100 Hz), **read latency and throughput** (1, 4, 16 clients in tight loops, FC4 of 1 register and of
min(100, all) registers, 5 s each), **write-forward** (FC5 on a coil to the `WRITE=` arriving at the REP; spaced: 60 writes 1.2 s apart, rapid: 100 writes 60-150 ms apart), **drops** (30 s of full-cycle stream with every counter read in a tight loop,
then every register compared with the last cycle). DNP3 (`-dnp3`): idle, stream only, class-0 poll latency (300 polls, 20 ms apart), back-to-back polls, stream-to-DNP3-visible (about 30 flips).
Main rates: S (15 tags) 10 Hz, M (800 tags) 100 Hz, L (8112 tags) 10 Hz.

Output per run: `<stack>_<P>_<proto>_rep<k>.metrics.csv` (`phase,variant,metric,value`), `.s2r.csv` and `.wf.csv` (every flip's / write's delay, -1 = never seen), `.driver.log`, `.env.txt` (commit, binary hash, image id, config hash,
host load, other containers), `.fd.log.gz` (the device's own log).
