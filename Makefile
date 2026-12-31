# Everything that needs cargo runs in the ff-rust container (infra/docker/Dockerfile); the Mac needs only docker and uv.
IMAGE := ff-rust:22.04
PLATFORM ?= linux/arm64
# CARGO_JOBS caps rustc per container (ww-183): target-linux is a bind mount on Docker Desktop (virtiofs), and with the default of one job per core
# several containers building at once read crates their neighbours had just written and failed with E0463 "can't find crate" (3 of 6 clean builds in
# 3-container rounds; 0 of 6 with the target dir on a named volume, 0 of 15 with 4 jobs). This is a mitigation, not a cure: the bind mount is still the cause, and a named
# volume would remove it. 4 jobs costs clean-build time (about 3m55s against 2m14s at the default). `make CARGO_JOBS=8` to trade the margin for speed.
# With the named volume (TARGET_VOLUME=1, the default) there is no virtiofs, so the cap is off and cargo uses one job per core of the container.
# The bind mount (TARGET_VOLUME=0, used by CI) keeps 4 jobs.
# A caller's CARGO_BUILD_JOBS (environment or make argument) is the default for CARGO_JOBS, so cargo's own limit reaches the container too.
CARGO_JOBS ?= $(or $(CARGO_BUILD_JOBS),$(if $(filter 1,$(TARGET_VOLUME)),,4))
# Memory (ferrofire-5ms: "collect2: ld terminated with signal 9" linking llvm-cov test binaries while the Docker VM had 31 GiB): measured on the
# 64 GiB VM, two clean instrumented builds (cargo build --tests under cargo llvm-cov's flags) at once in separate containers at 4 jobs: the largest
# link is 1.10 GiB resident (studio_mcp; 256 links, none above 1.1 GiB), a container peaks at 6.2 GiB, both together 12.3 GiB, no kill. The kills were the VM
# running out under several workflows' builds and test runs at 31 GiB, not one link: keep Docker Desktop's memory at 64 GiB.
# Link time (perf wymg.3): dev and test builds link with the toolchain's rust-lld and keep line tables only (an incremental rebuild after a change to src/lib.rs
# fell from a median of 231 s to 24 s, measured at the old 4-job cap against no cap with lld and line tables). `make DEV_DEBUG=full` gives full debug info for a debugger. `make DEV_LLD=0` links with GNU ld. Release builds and fuzz builds do not use these: they run through $(INR), which has no RUSTFLAGS.
# Where cargo builds (ferrofire-649): TARGET_VOLUME=1 (default) puts target-linux on a per-worktree Docker named volume (ff-target-<dir>-<hash>, mounted
# over /src/target-linux after the /src bind mount, so the in-container path is unchanged), which removes the virtiofs cause described above.
# `make TARGET_VOLUME=0 ...` restores the plain bind mount. Host-side readers get binaries through PUBLISH (copies into the host's target-linux/).
TARGET_VOLUME ?= 1
TARGET_VOL := $(shell tools/target-volume.sh $(CURDIR))
VOLMNT := $(if $(filter 1,$(TARGET_VOLUME)),-v $(TARGET_VOL):/src/target-linux)
# crapper, dryer and mutator fetch their tree-sitter grammar on first use; keeping it in the build dir means one download per
# worktree (and one CI cache), not one per container run.
DEV_DEBUG ?= line-tables-only
DEV_LLD ?= 1
RUST_TC := $(shell sed -n 's/^channel = "\(.*\)"/\1/p' rust-toolchain.toml)
RUST_HOST := $(if $(findstring arm64,$(PLATFORM)),aarch64,x86_64)-unknown-linux-gnu
GCC_LD := /root/.rustup/toolchains/$(RUST_TC)-$(RUST_HOST)/lib/rustlib/$(RUST_HOST)/bin/gcc-ld
# RUSTFLAGS has spaces, so it goes to docker by name (-e RUSTFLAGS) from make's environment: IN is passed on as one word list to tools/mutate-changed.sh and must hold no quotes or spaces inside a word.
ifeq ($(DEV_LLD),1)
export RUSTFLAGS := -C link-arg=-fuse-ld=lld -C link-arg=-B$(GCC_LD)
DEV_ENV := -e RUSTFLAGS
endif
DOCKER_BASE := docker run --rm --platform $(PLATFORM) -v $(CURDIR):/src $(VOLMNT) -w /src -e CARGO_TARGET_DIR=/src/target-linux $(if $(CARGO_JOBS),-e CARGO_BUILD_JOBS=$(CARGO_JOBS)) -e NEXTEST_PROFILE -e TREE_SITTER_LANGUAGE_PACK_CACHE_DIR=/src/target-linux/tree-sitter-grammars
DOCKER_RUN := $(DOCKER_BASE) -e CARGO_PROFILE_DEV_DEBUG=$(DEV_DEBUG) $(DEV_ENV)
IN := $(DOCKER_RUN) $(IMAGE)
# INR: the same container without the dev link flags, for release builds and cargo-fuzz (nightly, its own sanitizer flags).
INR := $(DOCKER_BASE) $(IMAGE)
# $(call PUBLISH,debug/ferrofire ...): copy those files from the container's target-linux to the host's target-linux/, for what runs outside the build
# container (conformance, bench and hil scripts, scp to a board). Nothing to do with TARGET_VOLUME=0, where the host dir is the build dir.
PUBLISH = $(if $(VOLMNT),$(DOCKER_RUN) -v $(CURDIR)/target-linux:/out $(IMAGE) sh -c 'for f in $(1); do mkdir -p /out/$$(dirname $$f) && cp -f target-linux/$$f /out/$$f; done')
# ub-mode thresholds: CRAP < 10 per function (worst allowed 9.99), dryer similarity < 0.8.
CRAP_MAX := 9.99
DRY_MIN := 0.8
# mutator rewrites src/ in place while it runs, so building or testing at the same time compiles a mutant
# (ww-clk: a flipped `+ 1` panicked as "subtract with overflow"). make mutate holds this lock; src-free refuses.
# ponytail: pid lock; a kill -9 of make leaves a stale file that src-free ignores because the pid is gone.
MUTATE_LOCK := .mutate.lock
# One test run of mutator (the baseline and each mutant) is `cargo test` under coreutils timeout, so a test binary that stalls is killed with its
# process group and the mutant counts as killed instead of the run idling for hours (ww-xkw). Seconds; raise it if a cold baseline build needs more.
MUTATE_TIMEOUT ?= 1200
MUTATE_TEST = timeout -k 10 $(MUTATE_TIMEOUT) cargo test

ANALYZE_CASES := case9 case14 case30 case57 case118 case300
.PHONY: test-one vendored-test siren-check feeder-fixtures ieee13-export ieee123-export ieee8500-export ieee8500-baseline ieee8500 ieee8500-states helics physics dut netns differential diff-dnp3 diff-modbus diff-udp diff-serial diff-serial-mismatch testpeers conformance conformance-selftest src-free help wireshark zeek-iccp zeek-iccp-coexist opc-e2e bench bench-report bench-dg bench-dg-report bench-control bench-fdmicro bench-maxrate bench-maxrate-control modbac-image modbac-test bench-test bench-vol-test bacnet-peer charts image rtu-image rtu-image-smoke fmt fmt-check lint test golden golden-hw golden-pv-committed golden-analyze-committed golden-cpf-committed golden-opf-committed linux crap dry deny mutate mutate-changed fuzz fuzz-smoke fuzz-smoke-ci check clean web web-check web-e2e e2e-up e2e-down gallery docs lock-and-dam-bench hil-arduino hil-arduino-fake tamu ieee-pes ieee8500-published tr18 ieee34-fixture perf emt emt-bench
help:    # list targets
	@grep -E '^[a-z0-9-]+:.*#' $(MAKEFILE_LIST) | sed -E 's/^([a-z0-9-]+):[^#]*#/\1\t/'
src-free:   # fail fast while make mutate is rewriting src/
	@if [ -e $(MUTATE_LOCK) ] && kill -0 "$$(cat $(MUTATE_LOCK))" 2>/dev/null; then \
	  echo "make mutate (pid $$(cat $(MUTATE_LOCK))) is rewriting src/; wait for it to finish" >&2; exit 1; fi
image:   # build the ff-rust container if missing (rebuild: docker build -t ff-rust:22.04 infra/docker)
	@docker image inspect $(IMAGE) >/dev/null 2>&1 || docker build --platform $(PLATFORM) -t $(IMAGE) infra/docker
fmt: image src-free   # cargo fmt
	$(IN) cargo fmt
fmt-check: image src-free   # cargo fmt --check
	$(IN) cargo fmt --check
lint: image src-free   # cargo clippy --all-targets -D warnings
	$(IN) cargo clippy --all-targets -- -D warnings
vendored-test: image src-free   # the unit tests of the patched crate in third_party/ (it is not a workspace member, so cargo nextest skips them); the skipped one reads a file that the published crate lacks
	$(IN) cargo test --manifest-path third_party/async-opcua-server/Cargo.toml --lib -- --skip server_conf_limits_match_struct_field_names
golden:  # PYPOWER 5.1.19 and pandapower 3.5.6 reference results -> target/golden (needs uv and network or a warm uv cache for both PYPOWER and pandapower; generated, never committed; the offline set under tests/golden/committed/ needs neither and is what verify_power uses)
	uv run --python 3.11 --with PYPOWER==5.1.19 --with 'numpy<2' --with 'scipy<1.14' python -I -W ignore tests/golden/gen_pypower.py target/golden
	uv run --python 3.11 --with pandapower==3.5.6 --with numpy==2.4.6 --with scipy==1.17.1 --with pandas==2.3.3 python -I -W ignore tests/golden/gen_pandapower.py target/golden
	uv run --python 3.11 --with PYPOWER==5.1.19 --with 'numpy<2' --with 'scipy<1.14' python -I -W ignore tests/golden/gen_analyze.py pypower target/golden $(ANALYZE_CASES)
	uv run --python 3.11 --with PYPOWER==5.1.19 --with 'numpy<2' --with 'scipy<1.14' python -I -W ignore tests/golden/gen_ptdf.py pypower target/golden $(ANALYZE_CASES)
	uv run --python 3.11 --with pandapower==3.5.6 --with numpy==2.4.6 --with scipy==1.17.1 --with pandas==2.3.3 python -I -W ignore tests/golden/gen_analyze.py pandapower target/golden $(ANALYZE_CASES)
	uv run --python 3.11 --with pandapower==3.5.6 --with numpy==2.4.6 --with scipy==1.17.1 --with pandas==2.3.3 python -I -W ignore tests/golden/gen_sc.py pandapower target/golden $(ANALYZE_CASES)
golden-hw:  # the independent hw::decode / hw::encode corpus -> tests/golden/committed/hw_codec.json (python stdlib only; commit the result)
	python3 -I tests/golden/gen_hw.py tests/golden/committed
golden-pv-committed:  # stock bennu's PyPower provider after a write to a PV bus, case14 -> tests/golden/committed/bennu_pv_write_case14.json (commit the result; needs docker and the stock image, qa/bench/stock_image.sh)
	$(TP) docker run --rm --network none -v "$(CURDIR)/tests/golden:/golden" ffc-stock-2026.11.03:22.04 python3 -I /golden/gen_bennu_pv.py /golden/committed
golden-analyze-committed:  # the two offline Q-limited analysis, PTDF and short circuit goldens (case9, case14) -> tests/golden/committed (commit the result; needs uv and network or a warm cache)
	uv run --python 3.11 --with PYPOWER==5.1.19 --with 'numpy<2' --with 'scipy<1.14' python -I -W ignore tests/golden/gen_analyze.py pypower tests/golden/committed case9 case14
	uv run --python 3.11 --with PYPOWER==5.1.19 --with 'numpy<2' --with 'scipy<1.14' python -I -W ignore tests/golden/gen_ptdf.py pypower tests/golden/committed case9 case14
	uv run --python 3.11 --with pandapower==3.5.6 --with numpy==2.4.6 --with scipy==1.17.1 --with pandas==2.3.3 python -I -W ignore tests/golden/gen_analyze.py pandapower tests/golden/committed case9 case14
	uv run --python 3.11 --with pandapower==3.5.6 --with numpy==2.4.6 --with scipy==1.17.1 --with pandas==2.3.3 python -I -W ignore tests/golden/gen_sc.py pandapower tests/golden/committed case9 case14
golden-cpf-committed: golden  # the PV and QV goldens (case9..case300) from MATPOWER 8.1 runcpf in GNU Octave -> tests/golden/committed (commit the result; needs docker and network)
	tools/golden-cpf.sh
golden-opf-committed: golden  # the DC and AC OPF and MIPS goldens (case9..case300, the t_mips problems) from MATPOWER 8.1 rundcopf, mips and qps_mips in GNU Octave -> tests/golden/committed (commit the result; needs docker and network)
	tools/golden-opf.sh
test: golden image src-free   # unit + integration tests in the container with cargo-nextest, every test at once (no cargo needed on the host)
	$(IN) cargo nextest run --no-fail-fast
test-one: image src-free   # one tests/*.rs file in the container: make test-one T=analyze_power ARGS="name"
	$(IN) cargo test $$(tools/test-target.sh $(T) $(firstword $(ARGS))) $(ARGS)
emt: image src-free   # EMT spike crate qa/bench/emt (not in check): format check, clippy -D warnings, tests
	$(IN) sh -c 'cargo fmt --check --manifest-path qa/bench/emt/Cargo.toml && cargo clippy --manifest-path qa/bench/emt/Cargo.toml --all-targets -- -D warnings && cargo test --manifest-path qa/bench/emt/Cargo.toml'
emt-bench: image src-free   # EMT spike, release run: make emt-bench ARGS="--nodes 100 --steps 2000"
	$(INR) cargo run -q --release --manifest-path qa/bench/emt/Cargo.toml -- $(ARGS)
perf: image src-free   # runtime bench suite (qa/bench/perf/README.md): one pass, "B name seconds" lines; run qa/bench/perf/prep.sh once first
	$(IN) sh -c 'mkdir -p target-linux/perf-bin && cargo build --release --bin ferrofire --example perfbench && cp target-linux/release/ferrofire target-linux/release/examples/perfbench target-linux/perf-bin/'
	$(IN) bash qa/bench/perf/suite.sh target-linux/perf-bin
netns: image src-free   # ww-1df.27: RADIO publisher in a private netns with one interface address (needs a privileged container: CAP_SYS_ADMIN, /dev/net/tun)
	$(subst docker run --rm,docker run --rm --privileged,$(IN)) cargo test --test netns -- --nocapture
wireshark:   # tshark + Lua: datagram v1 test vector, and iccp.lua over tests/pcaps/iccp (field goldens, 0 malformed; host tool, not in check)
	tools/wireshark/test.sh
zeek-iccp:   # build the ICCP Spicy analyzer and run its btest suite on tests/pcaps/iccp in the ff-zeek container (--update: ZEEK_ICCP_FLAGS=--update)
	tools/zeek/iccp/test.sh $(ZEEK_ICCP_FLAGS)
zeek-iccp-coexist:   # ICCP analyzer next to CISA ICSNPP s7comm on tcp/102: DPD gives each its own flows (needs the testpeers image, Lima docker)
	tools/zeek/iccp/test-coexist.sh
dut: image src-free   # debug linux binaries the conformance targets run (target-linux/debug/ferrofire, examples/iccp-client); incremental, so a stale DUT is rebuilt (ww-tyc)
	$(IN) cargo build --bins --examples
	$(call PUBLISH,debug/ferrofire debug/examples/iccp-client)
linux: src-free   # glibc aarch64 binaries -> dist/ferrofire, dist/simulinksolver
	tools/build-linux.sh
rtu-image: linux   # Buildroot arm64 RTU image -> infra/image/out/ferrofire-rtu-arm64.qc2 (clean build ~20 min; infra/image/build.sh)
	infra/image/build.sh
rtu-image-smoke:   # boot the RTU image in QEMU (container, TCG) and run the SSH/telnet smoke checks
	infra/image/test/smoke.sh
# The instrumented tests run first and on their own: when one fails, cargo llvm-cov exits non-zero here with that test's name and output, before
# crapper reads any coverage. Left to crapper, a failing test made it score every function 0% and print "CRAP threshold exceeded: 90.0 > 10.0" (ferrofire-qc5).
# The coverage build links with the toolchain's rust-lld and keeps only line tables (coverage needs neither GNU ld nor full
# debug info), and runs the tests with cargo-nextest when the image has it: every test of every binary at once.
COV_ENV = S=$$(rustc --print sysroot); H=$$(rustc -vV | sed -n "s/^host: //p"); \
	export RUSTFLAGS="-C link-arg=-fuse-ld=lld -C link-arg=-B$$S/lib/rustlib/$$H/bin/gcc-ld" CARGO_PROFILE_DEV_DEBUG=line-tables-only; \
	RUNNER=$$(command -v cargo-nextest >/dev/null && echo "nextest --no-fail-fast")
crap: golden image src-free   # crapper: CRAP score per function, fails above $(CRAP_MAX); writes .metrics/crap.edn
	$(IN) bash -c '$(COV_ENV); mkdir -p target/coverage/rust && rm -f target/coverage/rust/lcov.info \
	  && cargo llvm-cov $$RUNNER --lcov --output-path target/coverage/rust/lcov.info \
	  && crapper --use-existing-coverage --threshold $(CRAP_MAX) src'
dry: image src-free   # dryer: duplicate candidates scoring >= $(DRY_MIN), fails if any (dryer itself always exits 0)
	$(IN) bash -c 'dryer --threshold $(DRY_MIN) src | tee /tmp/dry.out; ! grep -q ^DUPLICATE /tmp/dry.out'
deny: image   # cargo-deny: licences, advisories, bans, sources (deny.toml; advisories need network)
	$(IN) cargo deny check
mutate: golden image src-free   # mutator: mutation testing (slow, not part of check); survivors exit 3
	@echo $$$$ > $(MUTATE_LOCK); trap 'rm -f $(MUTATE_LOCK)' EXIT; $(IN) mutator --test-command '$(MUTATE_TEST)' src
BASE ?= main
TESTS ?=
mutate-changed: image src-free   # mutator on the lines changed since BASE (default main) in the scope listed in tools/mutate-changed.sh, coverage off; TESTS="a b" adds those tests/ binaries; survivors exit 3
	@echo $$$$ > $(MUTATE_LOCK); trap 'rm -f $(MUTATE_LOCK)' EXIT; IN='$(IN)' MUTATE_TIMEOUT=$(MUTATE_TIMEOUT) tools/mutate-changed.sh $(BASE) $(TESTS)
bench: image   # historical zmq vs nng benchmark matrix (NNG dropped 2026-11-09; needs the old nng build, ~1.2 h) -> docs/bench/results/raw; then: make bench-report
	python3 qa/bench/run.py
lock-and-dam-bench: image src-free   # one hour of lock-and-dam at dt 0.1, p99 < 1 ms (manual, not in check)
	$(INR) cargo test --release --test it_misc -- --ignored one_hour_in_real_time --nocapture
tamu: image src-free   # ACTIVSg200 vs its stored PowerWorld state (manual, not in check; fetches into target/tamu) -> docs/bench/results/tamu-activsg200-<date>.md
	qa/bench/tamu/fetch.sh
	$(IN) cargo test --test it_power verify_tamu:: -- --ignored --nocapture
	(printf '# ACTIVSg200 against its stored PowerWorld state, %s\n\nCase: MATPOWER 8.1 data/case_ACTIVSg200.m (sha256 in qa/bench/tamu/fetch.sh); Birchfield et al., IEEE Trans. Power Syst. 32(4), 2017, doi 10.1109/TPWRS.2016.2616385. Test: tests/verify_tamu.rs. ferrofire solves from a flat start at tol 1e-10, taps and switched-shunt Bs as stored, area interchange not enforced.\n\n' "$$(date +%F)"; cat target/tamu/report.md) > docs/bench/results/tamu-activsg200-$$(date +%F).md
IEEE_PES := https://cmte.ieee.org/pes-testfeeders/wp-content/uploads/sites/167/2017/08
ieee-pes: image src-free   # the IEEE 13, 34 and 123 node feeders vs the solutions IEEE PES published (manual, not in check; fetches into target/ieee-pes, never committed: no licence stated; needs uv and, off macOS, LibreOffice) -> docs/bench/results/ieee-pes-<date>.md
	mkdir -p target/ieee-pes
	for n in 13 34 123; do test -f target/ieee-pes/feeder$$n.zip || curl -fsSL -o target/ieee-pes/feeder$$n.zip $(IEEE_PES)/feeder$$n.zip || exit 1; done
	uv run --python 3.11 --with xlrd==2.0.1 python -I tests/golden/gen_ieee_pes.py target/ieee-pes target/ieee-pes
	$(IN) cargo test --test it_power verify_ieee_pes:: -- --include-ignored --nocapture
	(printf '# IEEE 13, 34 and 123 node feeders against the solutions IEEE PES published, %s\n\nWorst difference of each column. Data: feeder13.zip, feeder34.zip and feeder123.zip, https://cmte.ieee.org/pes-testfeeders/resources/ (sha256 in tests/golden/gen_ieee_pes.py; no licence stated, never committed). Test: tests/verify_ieee_pes.rs, which says what each network is.\n\n' "$$(date +%F)"; cat target/ieee-pes/report.md) > docs/bench/results/ieee-pes-$$(date +%F).md
ieee8500-published: image src-free ieee8500-export   # the IEEE 8500 vs its published OpenDSS solutions of 2010 (manual, not in check; put 8500node.zip from https://cmte.ieee.org/pes-testfeeders/resources/ in target/refdata/1eg-nolicence/, never committed: no licence stated) -> docs/bench/results/ieee8500-published-<date>.md
	mkdir -p target/ieee8500-published
	docker run --rm --platform linux/arm64 -v "$(CURDIR):/src" -w /src ff-physics:22.04 python3 tools/dss-export/export.py target/ieee8500/IEEETestCases/8500-Node/Master.dss target/ieee8500-published/ieee8500-balanced.feeder.json
	uv run --python 3.11 --with xlrd==2.0.1 python -I tests/golden/gen_ieee8500_published.py target/refdata/1eg-nolicence/8500node.zip target/ieee8500-published
	$(IN) cargo test --test it_power verify_ieee8500_published:: -- --include-ignored --nocapture
	(printf '# IEEE 8500 feeder against its published solutions, %s\n\nAbsolute differences. Data: 8500node.zip, https://cmte.ieee.org/pes-testfeeders/resources/ (sha256 in tests/golden/gen_ieee8500_published.py; no licence stated, never committed). The solutions are an OpenDSS run of 2010. Test: tests/verify_ieee8500_published.rs.\n\n' "$$(date +%F)"; cat target/ieee8500-published/report.md) > docs/bench/results/ieee8500-published-$$(date +%F).md
tr18: image src-free   # IEEE PES TR-18 39- and 68-bus power flows vs the published solutions (manual, not in check; needs the four files in target/refdata/vu3-nolicence, never committed: no licence stated; needs pdftotext)
	python3 -I tests/golden/gen_tr18.py target/refdata/vu3-nolicence target/tr18
	$(IN) cargo test --test it_power verify_tr18:: -- --ignored --nocapture
bench-report:   # tables, charts and docs/bench/transport-comparison.md from the raw results (needs uv)
	uv run --with matplotlib python qa/bench/report.py
charts:   # docs/img/charts/*.svg (+ CSVs) and docs/results.md from the committed raw results (needs uv)
	uv run --with matplotlib python qa/bench/charts.py
bench-dg: image   # datagram v1 matrix (age, netem loss, per-RTU fan-out, restarts, faults; about 1.5 h) -> docs/bench/results/raw-datagram-v1
	python3 qa/bench/run_dg.py
STACK ?= ferrofire
bench-control: image   # control-latency matrix (breaker flips, generator spin up/down, 1-10 RTUs; hours) -> docs/bench/results/control/$(STACK); STACK=ferrofire (see qa/bench/run_control.py for the env knobs)
	STACK=$(STACK) python3 qa/bench/run_control.py
bench-fdmicro: image   # field-device microbench, ferrofire vs stock bennu-field-deviced with a scripted provider (about 2 h, 3 reps) -> docs/bench/results/fdmicro; then: make charts (qa/bench/fdmicro/README.md)
	python3 qa/bench/fdmicro/run.py
bench-maxrate: image   # maximum publish rate, ferrofire provider -> ferrofire field device (3 reps, about 1.2 h) -> docs/bench/results/maxrate; then: make charts (qa/bench/maxrate/README.md)
	SECS=10 python3 qa/bench/maxrate/run.py
bench-maxrate-control: image   # grid flip latency at each engine dt (qa/bench/run_control.py DT_MS; about 1 h) -> docs/bench/results/maxrate/control/dt<ms>
	for d in 50 20 10 5 2 1; do DT_MS=$$d REPS=3 RS=1,10 CELLS=breaker:seq:100,breaker:sim:100 OUTDIR=docs/bench/results/maxrate/control/dt$$d python3 qa/bench/run_control.py || exit 1; done
hil-arduino-fake: src-free   # the UNO Q loopback check against a software fake (qa/bench/hil/run.sh): local, ferrofire in another container, and a broken-DAC negative control
	$(INR) cargo build --release --bin ferrofire
	$(call PUBLISH,release/ferrofire)
	sh qa/bench/hil/run.sh
hil-arduino: image src-free   # the loopback check against the real board: make hil-arduino HOST=<board ip> [PORT=502] [FERROFIRE_HOST=<jetson ip>] [PWM=1]
	@test -n "$(HOST)" || { echo "usage: make hil-arduino HOST=<board ip> [PORT=502] [FERROFIRE_HOST=<jetson ip>] [PWM=1]"; exit 2; }
	$(INR) cargo build --release --bin ferrofire
	$(call PUBLISH,release/ferrofire)
	docker run --rm --platform $(PLATFORM) -v $(CURDIR):/src:ro -w /src ff-physics:22.04 python3 -B qa/bench/hil/arduino_check.py --uno $(HOST):$(or $(PORT),502) \
	  --ferrofire-bin target-linux/release/ferrofire $(if $(FERROFIRE_HOST),--ferrofire-host $(FERROFIRE_HOST)) $(if $(PWM),--pwm)
bench-dg-report:   # docs/bench/datagram-v1-bench.md from the datagram v1 raw results
	python3 qa/bench/dg_report.py
FUZZ_TARGETS := request datagram expr model st fd_datagram fd_config fd_cmdif fd_modbus fd_modbus_client fd_dnp3 fd_dnp3_master fd_iec61850 fd_iccp fd_mqtt fd_scpi fd_hislip fd_vxi11
FUZZ_SECS ?= 10
fuzz-smoke: image   # every fuzz target for $(FUZZ_SECS)s each (CI); crashes land in fuzz/artifacts, turn each into a test
	$(INR) bash -c 'cd fuzz && for t in $(FUZZ_TARGETS); do cargo +nightly fuzz run $$t -- -max_total_time=$(FUZZ_SECS) -max_len=4096 || exit 1; done'
# CI form of fuzz-smoke: build every target once, then run the prebuilt binaries two at a time (any failing target fails the make).
# cargo-fuzz puts the binaries in <target dir>/<host triple>/release; corpus and artifacts live under fuzz/ as in fuzz-smoke.
fuzz-smoke-ci: image
	$(INR) bash -c 'set -e; cd fuzz && cargo +nightly fuzz build; d=/src/target-linux/$$(rustc +nightly -vV | sed -n "s/^host: //p")/release; \
	  printf "%s\n" $(FUZZ_TARGETS) | xargs -P2 -I{} bash -c "test -x $$d/{} && mkdir -p corpus/{} artifacts/{} && $$d/{} -max_total_time=$(FUZZ_SECS) -max_len=4096 -artifact_prefix=artifacts/{}/ corpus/{}"'
fuzz: image   # one target until it finds something: make fuzz T=expr (T defaults to request); Ctrl-C to stop
	$(INR) bash -c 'cd fuzz && cargo +nightly fuzz run $(or $(T),request)'
check: fmt-check lint test vendored-test crap dry deny bench-test   # every gate except mutate
# The stock oracle image ffc-stock-2026.11.03:22.04 (bennu v2026.11.03) and ferrofire-testpeers live on Docker Desktop's daemon, so the
# conformance targets use it. Override with TP_DOCKER_HOST=unix:///var/run/docker.sock (any daemon that has both images).
TP_DOCKER_HOST ?= unix://$(HOME)/.docker/run/docker.sock
# Set per command, not as a target-specific export: that would leak into prerequisites (dut, image) and build on the wrong daemon.
TP := DOCKER_HOST=$(TP_DOCKER_HOST)
testpeers:   # build the ferrofire-testpeers image (opendnp3, libiec61850, tshark, Zeek+ICSNPP, nmap); PLATFORM=linux/amd64 also works
	$(TP) docker build --platform $(PLATFORM) -t ferrofire-testpeers infra/docker/testpeers
conformance: dut   # acceptance harness for one protocol vs the stock oracle: make conformance PROTO=dnp3 (see qa/conformance/README.md)
	@test -n "$(PROTO)" || { echo "usage: make conformance PROTO=dnp3"; exit 2; }
	$(TP) qa/conformance/run.sh $(PROTO)
helics: dut   # ferrofire run as a HELICS federate next to a Python controller federate (qa/bench/helics, ww-7mw.4); needs the ff-physics image
	sh qa/bench/helics/run.sh
feeder-fixtures:   # regenerate tests/fixtures/feeder/{ieee13,ieee123}.{feeder,events,event-tags,controls}.json with OpenDSS in ff-physics:22.04 (tools/dss-export/README.md)
	sh tools/dss-export/export.sh fixtures
ieee34-fixture:   # regenerate tests/fixtures/feeder/ieee34.feeder.json with OpenDSS in ff-physics:22.04 (load model 1)
	sh tools/dss-export/export34.sh
ieee13-export:   # the IEEE 13-node feeder file (load model 1) into target/ieee13/ for the ieee13 template (git-ignored)
	sh tools/dss-export/export.sh 13
ieee123-export:   # the IEEE 123-node feeder file (load model 1) into target/ieee123/ for the ieee123 template (git-ignored)
	sh tools/dss-export/export.sh 123
ieee8500-export:   # the IEEE 8500 feeder and events files into target/ieee8500/ (git-ignored; several minutes)
	sh tools/dss-export/export.sh 8500
ieee8500: image src-free ieee8500-export   # the IEEE 8500 as a ferrofire model: the #[ignore] 8500 tests, ferrofire check and bench data/models/ieee8500.yaml --seconds 30 -> docs/bench/results/ieee8500-feeder.md (manual gate, not CI; needs make ieee8500-baseline's json for the side by side)
	uv run --python 3.11 --with 'numpy<2' --with 'scipy<1.14' python -I tests/golden/gen_lu.py --feeder target/ieee8500/ieee8500.feeder.json target/ieee8500/lu.json
	sh qa/bench/ieee8500/feeder.sh
ieee8500-baseline:   # bennu's OpenDSS provider on the IEEE 8500: solve and publish times, bytes, tags (qa/bench/ieee8500/README.md); SECONDS_RUN=60 for a smoke run
	sh qa/bench/ieee8500/run.sh
ieee8500-states: image src-free ieee8500-export   # the 8500 in three states (stock-controls OpenDSS, the fixture, ferrofire with controls on) -> docs/bench/results/ieee8500-states-<date>.md (manual, not CI)
	sh qa/bench/ieee8500/states.sh
physics: src-free   # bennu's OpenDSS and HELICS providers drive our field device and stock's, same registers (ww-82n; qa/bench/physics/README.md)
	$(INR) cargo build --release --bin ferrofire
	$(call PUBLISH,release/ferrofire)
	sh qa/bench/physics/run.sh $(SCENARIO)
siren-check: src-free   # bennu's unchanged pybennu-siren on a software LabJack against ferrofire on data/models/soap.yaml, both directions (docs/siren.md; SAMPLES=300 for the report numbers)
	$(INR) cargo build --release --bin ferrofire
	$(call PUBLISH,release/ferrofire)
	sh qa/bench/siren/run.sh
opc-e2e: dut   # ferrofire opc against a fake RTU, driven by asyncua 2.1.0 in python:3.12-slim (qa/conformance/opc/); one PASS or FAIL line per check
	qa/conformance/opc/e2e.sh
conformance-selftest:   # prove the harness fails on a damaged and on an empty capture (negative control)
	$(TP) SELFTEST=1 qa/conformance/run.sh dnp3
.PHONY: opc-parity
opc-parity: dut   # the pinned Python OPC UA gateway and ferrofire opc on the same fake RTUs, both real range configs; PY_GATEWAY=<file> or RANGE=<range checkout> (qa/conformance/opc/parity.sh)
	qa/conformance/opc/parity.sh

differential: dut   # one differential probe against the stock oracle or our binary: make differential PROTO=dnp3 WHO=stock|rust SET=diff|big|out|grp|cfg|ovf|nack|nopv
	@test -n "$(PROTO)" -a -n "$(WHO)" || { echo "usage: make differential PROTO=dnp3 WHO=stock|rust [SET=diff|big|out|grp|cfg|ovf|nack|nopv]"; exit 2; }
	$(TP) qa/conformance/differential.sh $(PROTO) $(WHO) $(or $(SET),diff)
diff-dnp3: dut   # our DNP3 outstation vs the recorded stock transcripts, live in containers
	@for s in diff big out grp cfg ovf nack nopv; do $(TP) qa/conformance/differential.sh dnp3 rust $$s | diff qa/conformance/dnp3/stock-$$s.golden - && echo "dnp3 $$s: byte-equal to stock" || exit 1; done
diff-modbus: dut   # our Modbus server vs the recorded stock transcripts, live in containers
	@for s in diff waterway edges; do $(TP) qa/conformance/differential.sh modbus rust $$s | diff qa/conformance/modbus/stock-$$s.golden - && echo "modbus $$s: byte-equal to stock" || exit 1; done
diff-udp: dut   # our DNP3 outstation on udp:// (ww-8l7) vs the recorded stock TCP transcripts: the same requests as datagrams
	@mkdir -p target; for s in diff big out grp cfg ovf nack nopv; do \
	  sed 's/^second connection: closed$$/second connection: skipped on udp/' qa/conformance/dnp3/stock-$$s.golden > target/udp-want.txt; \
	  UDP=20000 $(TP) qa/conformance/differential.sh dnp3 rust $$s | diff target/udp-want.txt - && echo "dnp3 $$s on udp: byte-equal to stock" || exit 1; done
SERIAL_SETTINGS := \# serial line: 9600 8N1 flow=none raw
diff-serial: dut   # both servers on a serial line (a paced 9600 8N1 pty relayed to the TCP port, ww-8k4, ww-y51) vs the stock transcripts and port settings
	@mkdir -p target; for s in diff waterway edges; do g=qa/conformance/modbus/stock-serial-$$s.golden; [ -f $$g ] || g=qa/conformance/modbus/stock-$$s.golden; \
	  { cat $$g; echo "$(SERIAL_SETTINGS)"; } > target/serial-want.txt; \
	  SERIAL=listen:5502 $(TP) qa/conformance/differential.sh modbus $(or $(WHO),rust) $$s 2>/dev/null | diff target/serial-want.txt - && echo "modbus $$s on serial: byte-equal to stock" || exit 1; done
	@for s in diff big out grp cfg ovf nack nopv; do g=qa/conformance/dnp3/stock-serial-$$s.golden; [ -f $$g ] || g=qa/conformance/dnp3/stock-$$s.golden; \
	  { cat $$g; echo "$(SERIAL_SETTINGS)"; } > target/serial-want.txt; \
	  SERIAL=listen:20000 $(TP) qa/conformance/differential.sh dnp3 $(or $(WHO),rust) $$s 2>/dev/null | diff target/serial-want.txt - && echo "dnp3 $$s on serial: byte-equal to stock" || exit 1; done
diff-serial-mismatch: dut   # negative control: on a line at another speed or parity neither stock nor ours may give the stock transcript (WHO=stock rust)
	@mkdir -p target; for line in 19200-8N1 9600-8E1; do for who in $(or $(WHO),stock rust); do \
	  for job in modbus,5502,waterway dnp3,20000,big; do p=$${job%%,*}; rest=$${job#*,}; port=$${rest%%,*}; set=$${rest#*,}; \
	    SERIAL=listen:$$port SERIAL_LINE=$$line $(TP) qa/conformance/differential.sh $$p $$who $$set 2>target/serial-mismatch.err >target/serial-mismatch.txt; \
	    if diff -q qa/conformance/$$p/stock-$$set.golden target/serial-mismatch.txt >/dev/null; then echo "$$p $$who at $$line: talks, it should not"; exit 1; fi; \
	    grep -q MISMATCH target/serial-mismatch.err || { echo "$$p $$who at $$line: the relay saw no mismatch"; exit 1; }; \
	    echo "$$p $$who at $$line: no stock transcript, as it should ($$(grep -m1 MISMATCH target/serial-mismatch.err))"; \
	  done; done; done

bench-vol-test:   # qa/bench/vol.py tests: need docker and ff-rust:22.04, make and remove one scratch volume
	$(TP) python3 qa/bench/test_vol.py
bench-test:   # the unit tests of the bench scripts (python3 stdlib only)
	PYTHONDONTWRITEBYTECODE=1 python3 -m unittest qa/bench/test_control_join.py qa/bench/test_maxrate_gen.py qa/bench/test_gen_grid.py
modbac-image:   # build ff-modbac:22.04, the BACnet module image (data/modules/bacnet/Dockerfile: ff-physics + bacpypes3)
	$(TP) docker build --platform $(PLATFORM) -t ff-modbac:22.04 data/modules/bacnet
modbac-test: modbac-image   # the BACnet module's tests (pytest, a scripted device and a bacpypes3 peer) in ff-modbac
	$(TP) docker run --rm --platform $(PLATFORM) -e PYTHONDONTWRITEBYTECODE=1 -v $(CURDIR):/src -w /src/data/modules/bacnet ff-modbac:22.04 python3 -m pytest -q -p no:cacheprovider test_module.py

bacnet-peer:   # opt-in BACnet4J peer lane (qa/conformance/README.md): make bacnet-peer WHO=rust|stock BACNET4J_IMAGE=...; skips without the image
	$(TP) qa/conformance/bacnet-peer/peer.sh $(or $(WHO),rust)

web:   # build the studio editor (Node on the host, not in the container) -> studio/web/dist, embedded by the next cargo build
	cd studio/web && npm ci && npm run build
web-check:   # editor gates: tsc --noEmit (strict), vitest, licence check
	cd studio/web && npm ci && npm run check
e2e-up: web   # start the release studio for browser tests: container ff-e2e on 127.0.0.1:17654, token e2e, scratch models ieee9 + lock-and-dam + ieee13 (feeder), and a small range (tests/fixtures/range/e2e: provider, one live and one dead field device, an OPC UA gateway)
	$(INR) cargo build --release
	-docker stop ff-e2e >/dev/null 2>&1
	docker run -d --rm --name ff-e2e --platform $(PLATFORM) -p 127.0.0.1:17654:7654 -v $(CURDIR):/src $(VOLMNT) -w /src $(IMAGE) \
	  sh -c 'mkdir -p /tmp/e2e && cp data/models/ieee9.yaml data/models/lock-and-dam.yaml data/models/tank-start-stop.yaml /tmp/e2e/ && cp tests/fixtures/feeder/ieee13.feeder.json tests/fixtures/feeder/ieee123.feeder.json /tmp/e2e/ && cp tests/fixtures/feeder/ieee13.e2e.yaml /tmp/e2e/ieee13.yaml && F=target-linux/release/ferrofire R=tests/fixtures/range/e2e && ($$F run $$R/model.yaml --server tcp://127.0.0.2:5555 --publish "udp://127.0.0.2;239.0.0.1:40000" >/tmp/e2e-provider.log 2>&1 &) && mkdir -p /tmp/e2e/live && { cat $$R/injects/override/e2e-fd_config.xml; echo "<!-- live -->"; } >/tmp/e2e/live/e2e-fd.xml && printf "#!/bin/sh\\nexec /src/$$F \"\$$@\" --control tcp://127.0.0.3:1340\\n" >/tmp/e2e/fw && chmod +x /tmp/e2e/fw && ($$F watch --firmware /tmp/e2e/fw --file /tmp/e2e/live/e2e-fd.xml --run-dir /tmp/e2e/run >/tmp/e2e-fd.log 2>&1 &) && ($$F opc --config $$R/injects/opc_gateway.json --control tcp://127.0.0.6:1340 >/tmp/e2e-opc.log 2>&1 &) && exec $$F studio --dir /tmp/e2e --range $$R --range-allow-loopback --listen 0.0.0.0:7654 --token e2e' >/dev/null
	n=0; until curl -sf http://127.0.0.1:17654/ >/dev/null; do n=$$((n+1)); [ $$n -lt 60 ] || { docker logs ff-e2e; docker stop ff-e2e; exit 1; }; sleep 1; done
e2e-down:   # stop the e2e studio container (fine if none runs)
	-docker stop ff-e2e >/dev/null 2>&1
web-e2e: web e2e-up   # browser proof: Playwright on the host in Chrome against the e2e studio
	cd studio/web && npx playwright test; rc=$$?; $(MAKE) -C $(CURDIR) e2e-down; exit $$rc
gallery: web e2e-up   # sharp screenshots (2x, dark and light) of every main view and element crops -> target/gallery; the studio's scratch models, data/models/ untouched
	mkdir -p target/gallery && rm -f target/gallery/*.png
	cd studio/web && node e2e/gallery.mjs 'http://127.0.0.1:17654/?token=e2e' ../../target/gallery; rc=$$?; $(MAKE) -C $(CURDIR) e2e-down; exit $$rc

docs:   # build the docs site (MkDocs Material, strict) into target/site; needs uv
	NO_MKDOCS_2_WARNING=1 uv run --with mkdocs-material==9.8.2 mkdocs build --strict

clean:   # remove build output and metrics
	rm -rf target target-linux target-bench dist .metrics
	-docker volume rm $(TARGET_VOL) >/dev/null 2>&1   # this worktree's build volume (ff-target-*), if any
