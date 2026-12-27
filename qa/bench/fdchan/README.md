# Field-device channel bench (fdchan)

The same tags served on N Modbus channels by **one process** (N `<modbus-server>`s in one config) or by **N processes** (one server
each), for ferrofire and stock `bennu-field-deviced` (which can run only one `modbus-server` per process). Report:
[docs/bench/field-device-channels.md](../../../docs/bench/field-device-channels.md); raw: `docs/bench/results/fdchan/`.

```
python3 qa/bench/fdchan/run.py                         # builds ferrofire and the harness in ff-rust, runs the matrix (about 2 h), finished runs are skipped
NOBUILD=1 REPS=1 TAGS=100 CHANNELS=5 OUTDIR=target-bench/fdchan/smoke python3 qa/bench/fdchan/run.py     # one cell into a scratch dir
NOBUILD=1 REPS=1 TAGS=100 STACKS=stock-1p python3 qa/bench/fdchan/run.py                                  # sanity: stock serves only the first server
CHART_SVG=docs/img/charts/13-fd-channels.svg uv run --with matplotlib python qa/bench/fdchan/report.py    # summary.md/.csv/.png and the docs chart
```

The harness builds with `--locked`. After a ferrofire release or a dependency change the build stops and says so: run
`cargo update --workspace` in this folder and commit `Cargo.lock`.

Needs `ff-rust:22.04` (`make image`) and `ffc-stock-2026.11.03:22.04` (`sh qa/bench/stock_image.sh`) on the default docker daemon.

## Parts

- `gen.py`: configs and layouts for 10, 50, 100, 1000 tags (fdmicro's layout, `qa/bench/fdmicro/gen.py`, at 10 Hz): `T<t>-p<port>.xml` (one
  server on one port), `T<t>-N<n>-1p.xml` (N servers on 502 .. 502+N-1), `T<t>.json`.
- `src/main.rs` (`fdchan`): fdmicro's scripted provider and REP, copied, and phases that run on every channel at once: idle and stream
  CPU/RSS (15 s windows: `/proc` CPU is in 10 ms ticks), stream to register with one tight FC2 poller per channel (pooled delay and
  per-flip spread across channels), FC4 read throughput with 1 and 4 clients per channel, and an end-state check of every register on
  every channel. Exit 3 when a channel never shows the stream (the `stock-1p` sanity arm expects it).
- `run.py`: one device container (alias `rtu`) running all N processes, so the harness (alias `provider`, `--pid container:ffc-fd`)
  sums CPU and RSS over them by `comm`. Several stock daemons in one container need `--env <name>` each (one pid file per instance).
  Stacks `ferrofire-1p`, `ferrofire-np`, `stock-np`; the first stack rotates with the rep.
- `report.py`: median of reps per (stack, tags, channels) into `summary.md` / `summary.csv`, and the chart.

Output per run: `<stack>_T<t>_N<n>_rep<k>.metrics.csv` (`phase,variant,metric,value`), `.s2r.csv` (every flip on every channel, -1 =
never seen), `.driver.log`, `.env.txt` (commit, binary hash, image id, host load), `.fd.log.gz`.
