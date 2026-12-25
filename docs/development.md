# Development

Build, test and release notes for working on ferrofire itself. To just run it, see [Install](install.md).

## Toolchain and build

- The compiler is pinned in `rust-toolchain.toml` (exact version, with `rust-version` in `Cargo.toml` and `infra/docker/Dockerfile` kept in step; `tests/it_misc/toolchain.rs` checks it). To bump: change all three, then `docker build -t ff-rust:22.04 infra/docker`.
- Requirements: Docker. Cargo is **not** needed on the host. `make golden` and `make docs` need [uv](https://docs.astral.sh/uv/); `make web` (the Studio editor) needs Node.
- `make test`: builds the `ff-rust:22.04` container and runs every unit and integration test.
- `make docs`: builds this site (MkDocs Material, strict) into `target/site`. Open `target/site/index.html`.
- Build dir: `make` builds into `/src/target-linux` inside the container, on a per-worktree Docker named volume. The host's `target-linux/` is therefore not the build dir; `make dut` (a debug `ferrofire` for conformance and the `diff-*` targets) copies a binary out, as do `hil-arduino*`, `physics` and `siren-check` (release `ferrofire`), and `tools/build-linux.sh` writes `dist/`. See [the build volume](#the-build-volume) below.
- `make golden`: generates PYPOWER 5.1.19 reference results into `target/golden` (needs `uv`; never committed). `make test` runs it first.
- `make linux`: builds glibc aarch64 binaries into `dist/ferrofire` and `dist/simulinksolver`.
- `PLATFORM=linux/amd64 tools/build-linux.sh`: the same for x86-64, into `dist/linux-amd64/` (the arm64 `dist/` is untouched). It uses its own image `ff-rust:22.04-amd64` and target dir `target-linux-amd64`, so arm64 and amd64 artifacts never mix. On an Apple-silicon Mac Docker emulates amd64: measured 4m42s cold with cargo's default jobs (image build 2m50s, release build 1m48s); later runs reuse the cached image and target dir. `CARGO_BUILD_JOBS=n` is passed through if set. Check: `docker run --rm --platform linux/amd64 -v $PWD/dist/linux-amd64:/d ubuntu:22.04 /d/ferrofire --version`.
- amd64 guest overlay: `PLATFORM=linux/amd64 infra/deploy/build-overlay.sh` installs `dist/linux-amd64/ferrofire` into `infra/deploy/overlays/ferrofire-amd64/` (the recipe `infra/deploy/recipes/bennu-ferrofire-amd64.env` uses this overlay; the default arm64 run is unchanged and writes `infra/deploy/overlays/ferrofire/`; any other PLATFORM is refused). The Buildroot image (`infra/image/build.sh`) is arm64 only (aarch64 defconfig, kernel and grub-efi) and refuses `PLATFORM=linux/amd64`; `infra/image/board/ferrofire-rtu/post-build.sh` takes `FERROFIRE_BIN` (default `dist/ferrofire`) for a future x86-64 defconfig.
- Logging uses `tracing` (`src/trace.rs`): lines are `Warn: text` / `Info: text` on stderr, info and up, as before (warns that can repeat stay rate-limited). The level and the destination (stderr or a file) are reload-able while the process runs (`trace::set_level`, `trace::set_output`).

### Release profile flags

The release profile is `opt-level = 2`, `strip = true`, no LTO and 16 codegen units. We measured other flags on the code after the runtime speed PRs (#158 to #166), on arm64 glibc only, and kept the profile. No variant ran faster overall. Single rows that got faster were offset by other rows that got slower beyond the spread.

- Variants: `codegen-units = 1`, `lto = "thin"`, `lto = "fat"`, fat plus one unit, and that plus `opt-level = 3`.
- Run time: 15 rows of `qa/bench/perf`, 5 passes in turn, median of each row. The geometric mean of all rows moved between -0.7 % and +0.7 %. The best single rows moved by 2 to 7 %. Some rows (`n1_300_1thr`, `ring200`) got 4 to 6 % slower with fat LTO or one codegen unit.
- Clean build, 8 jobs: base 60 s, thin 64 s, one unit 128 s, fat 146 s, fat plus one unit 183 s, plus `opt-level = 3` 190 s. Binary size: base 37.9 MB, thin 39.1 MB, one unit 30.7 MB, fat 33.5 MB, fat plus one unit 30.6 MB, plus `opt-level = 3` 32.2 MB.
- Do not use `panic = "abort"`: `src/transport/zmq.rs` and `src/studio/run.rs` use `catch_unwind`. Do not use `target-cpu=native`: the binaries must run on other machines.
- A smaller binary is the only gain. It costs 2 to 3 times the build time of the release workflow, so it is not worth it now. Measure again if a run time bench becomes dominated by cross-module calls.

### The build volume

Docker Desktop's virtiofs bind mount is slow and caused E0463 "can't find crate" errors across parallel containers, so `make` builds into a named volume `ff-target-<dir>-<hash>` (`tools/target-volume.sh` prints the name) instead of the host bind mount. Anything that runs a binary outside the build container gets it from a copy: `make dut`, and the `hil-arduino*`, `physics` and `siren-check` targets, copy into the host's `target-linux/` as part of the target. To get one by hand, run `make dut` or `tools/build-linux.sh`.

- Dev and test builds link with rust-lld and keep line tables only. `make DEV_DEBUG=full` gives full debug info for a debugger. `make DEV_LLD=0` links with GNU ld. On the named volume cargo uses one job per core: if `ld` or `rustc` is killed by signal 9, use `make CARGO_JOBS=4` (a `CARGO_BUILD_JOBS` already set in your shell is used when `CARGO_JOBS` is not).
- `make TARGET_VOLUME=0 ...` restores the plain bind mount (the host dir is the build dir, nothing to copy). `qa/bench/*.py` run their own containers on the bind mount and are unchanged.
- Find the volumes with `docker volume ls --filter name=ff-target-`. `make clean` removes this worktree's. `docker volume ls -q --filter name=ff-target- | xargs docker volume rm` frees all of them (volumes in use are refused). Never use `docker volume prune`, which takes every unused volume.

## Testing and quality gates

How each component and protocol is tested, against what, and where the gaps are: [Testing](testing.md). The gates (`make check`,
`make crap`, `make dry`, `make deny`, `make mutate`, `make fuzz-smoke`) are described there.

A fuzz crash is written to `fuzz/artifacts/<target>/`; each one becomes a regression test in `tests/robust.rs` before the fix.

Most `tests/*.rs` files are modules of a `tests/it_*/main.rs`, so that a few binaries link in place of about 100. `make test-one T=<file>`
finds the right binary. Add a new file to one of these: CI also runs `it_misc`, `it_proto` and `it_fd` on macOS, `it_studio` and `it_power` on
Linux only. On a Mac, run `make golden` before the tests that read `target/golden`. Off Linux, the MQTT tests skip
without `mosquitto` on PATH. A test that needs Linux is marked ignored on macOS, with the reason. Give a file its own `[[test]]` in `Cargo.toml` only when it needs its own process (see the comment there).
A test fails when a file is in neither place.

`make mutate` runs each mutant's `cargo test` under `timeout` (`MUTATE_TIMEOUT`, default 1200 s), so a stalled test binary cannot hang the run.
For a branch, `make mutate-changed BASE=main TESTS="<tests/ file names>"` mutates only the changed lines, since `BASE`, of physics and math, protocol and hardware code and `third_party/` patches:
there a wrong operator gives a wrong number and no error (the list is in `tools/mutate-changed.sh`, the reason in [Testing](testing.md#quality-gates)).
It names the other changed `src/` files and skips them. It takes the lines
(from `git diff -U0`), with coverage off and each file's test command scoped to its module's unit tests plus the named `tests/`
binaries. A changed `third_party/*/src/` line is not in ferrofire's lib, so it runs the unit tests of its own crate, plus any named `tests/` binaries. Coverage was most of a scoped run's time (about 530 of 550 s for four mutants, 24 s without it).
The whole-tree `make mutate` is not part of the routine any more.

Logging and the `ferrofire log` control socket are described in [Tools](tools.md#log).

## Releases

[Releasaurus](https://releasaurus.rgon.io) keeps a release PR open on `main` (CalVer: the next version is the release date, `vYYYY.M.D` unpadded because Cargo needs semver; changelog from the conventional commits; `Cargo.toml` bump; one release per day). Merging it tags `vYYYY.M.D`, publishes the GitHub Release and attaches the binaries. Nothing else cuts a version.

A release attaches the [archives described in install](install.md) and `SHA256SUMS`; the release run builds `studio/web` first and checks that `ferrofire studio` serves the editor, not the "no editor" notice. The `nightly` prerelease is rebuilt from `main` every Monday.

## The IEEE 8500 gate

`make ieee8500` is a manual gate, not part of CI. It runs the 8500 tests, `ferrofire check` and `ferrofire bench data/models/ieee8500.yaml --seconds 30`, and writes [the report](https://github.com/adamsrnmsu/ferrofire/blob/main/docs/bench/results/ieee8500-feeder.md) next to bennu's [baseline](https://github.com/adamsrnmsu/ferrofire/blob/main/docs/bench/results/ieee8500-baseline.md) (`make ieee8500-baseline`). It fetches the 8500 data with `qa/bench/ieee8500/fetch.sh`. The 8500 has controls, so its p99 limit is 30% of dt (15 ms), not 25% (12.5 ms).
