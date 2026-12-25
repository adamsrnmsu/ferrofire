# qa/bench/ieee8500: bennu's OpenDSS provider on the IEEE 8500 feeder

The baseline phases 4-7 of the IEEE 8500 plan must beat. `make ieee8500-baseline` (10 minute loop; `SECONDS_RUN=60` for a smoke run) writes
`docs/bench/results/ieee8500-baseline.md`.

- `states.sh`, `states.py`: `make ieee8500-states`. Stock-controls OpenDSS, the fixture state and ferrofire after 600 s with
  controls on, side by side, in `docs/bench/results/ieee8500-states-<date>.md`.
- `fetch.sh [DEST]`: copies the 8500, 13 and 123 feeders from dss-extensions/electricdss-tst at a pinned SHA into `DEST`
  (default `target/ieee8500`, git-ignored). No-op when the data is there. The data is never committed. Phase 4 reuses it.
- `provider_wrap.py`: runs bennu's `pybennu-power-solver` unmodified, with timers wrapped around `Solution.Solve`, the provider's
  `__solve`, `__pack_message` and `Provider.publish`. `BASELINE_SHIM=1` also pads one private method's result (see the file and the report: the
  stock provider raises `KeyError: 'p1'` on the 8500's transformers).
- `baseline.py`: starts the wrapped provider in `ff-physics:22.04`, joins its publish group with a raw UDP socket, writes a load's `active`
  tag every `--dt` seconds and records solve, step, pack and publish times, tags, datagrams and bytes per publish.
- `report.py`: turns the JSON into the markdown. `run.sh`: the whole sequence (what the make target calls).

Needs docker and network (first run only, for the clone). The baseline needs no Rust; `ieee8500-states` builds ferrofire.
