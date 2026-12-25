# Real-time EMT spike: nodes per 50 us step on Arm cores

This is a spike for one question. How many electromagnetic-transient (EMT) nodes fit a 50 us step on a Jetson
AGX Orin? The board is not here. The numbers on this page come from a Mac, in a Linux virtual machine (VM). They
say nothing about real time on the Jetson. Design: [spec](https://github.com/adamsrnmsu/ferrofire/blob/main/docs/superpowers/specs/2026-12-24-emt-spike-design.md).
Raw output of every run: [results/emt/](https://github.com/adamsrnmsu/ferrofire/tree/main/docs/bench/results/emt).

## Result

Largest network that fits a 50 us step, three searches of 40 000 steps (2 s) a size. "Fits" means at most 0.1 % of
the steps take longer than 50 us.

| threads | nodes per thread, range | total nodes, range |
|---|---|---|
| 1 | 2262 to 2566 | 2262 to 2566 |
| 2 | 1882 to 2433 | 3764 to 4866 |
| 4 | 1023 to 2083 | 4092 to 8332 |
| 8 | 1215 to 1584 | 9720 to 12672 |

These sizes are not firm. In the 60 s runs below, three of the four thread counts missed the 0.1 % limit at their
median size.

## What was built

A small nodal EMT solver in Rust in `qa/bench/emt`. It is its own crate and is not part of the `ferrofire` binary.

- Trapezoidal companion models for R, L, C and series R-L, a source, and a lossless travelling-wave (Bergeron) line.
- The lines cut the network into one subsystem per thread. Each thread is pinned to one CPU. A spin barrier joins
  the threads at each step.
- The sparse LU is the product file `src/power/lu.rs`. Each solve allocates memory, and the times include that.
- The tests compare with closed forms: RC step, RL step, line delay and line reflections. They also check that the
  threaded result is bit identical to the serial one. Run them with `make emt`.

## Benchmark network

Each thread solves one radial feeder of `N` nodes. The feeders form a ring. The values below are constants in the
network builder (`qa/bench/emt/src/lib.rs`). They were chosen for the spike. **They do not describe a real feeder.**

| part | value |
|---|---|
| series R-L from node to node | 0.1 ohm, 1 mH |
| capacitor to ground at every node | 1 uF |
| load resistor to ground at nodes 9, 19, 29 and so on (from 0) | 1000 ohm |
| source at node 0 | 1 V peak cosine, 60 Hz, behind 1 ohm |
| line from the last node to node 0 of the next feeder | 400 ohm, delay of one step |
| time step | 50 us |

With one thread, the line joins the feeder to itself.

## Commands

The times below are from these commands. The make target builds in release mode and runs in the container. The
first command ran three times. Each of the others ran once.

```bash
make emt-bench
make emt-bench ARGS="--threads 1 --nodes 2384 --steps 1200000"
make emt-bench ARGS="--threads 2 --nodes 1914 --steps 1200000"
make emt-bench ARGS="--threads 4 --nodes 2049 --steps 1200000"
make emt-bench ARGS="--threads 8 --nodes 1552 --steps 1200000"
```

The defaults are `--threads 1,2,4,8 --dt-us 50 --steps 40000 --allow 0.001`. Thread `k` was pinned to vCPU `k`.
There was no `--mlock` and no real-time scheduling class.

A step time runs from the planned start of the step to the moment all threads are done. A step time above 50 us is
one overrun.

## Searches (40 000 steps a size)

The search doubles `N` and then bisects. A row shows the largest size that fitted. Times are in us.

| run | threads | nodes per thread | total nodes | p50 | p99 | p99.9 | max | overruns |
|---|---|---|---|---|---|---|---|---|
| 1 | 1 | 2566 | 2566 | 22.6 | 34.2 | 50.0 | 58.7 | 38 |
| 2 | 1 | 2262 | 2262 | 19.9 | 32.1 | 49.1 | 163.3 | 37 |
| 3 | 1 | 2384 | 2384 | 21.4 | 32.2 | 49.6 | 69.1 | 38 |
| 1 | 2 | 1882 | 3764 | 17.4 | 27.2 | 46.8 | 59.3 | 27 |
| 2 | 2 | 1914 | 3828 | 18.2 | 28.0 | 42.5 | 48.7 | 0 |
| 3 | 2 | 2433 | 4866 | 29.5 | 36.1 | 49.9 | 61.2 | 40 |
| 1 | 4 | 2083 | 8332 | 30.1 | 32.0 | 47.2 | 149.4 | 31 |
| 2 | 4 | 2049 | 8196 | 29.7 | 30.8 | 48.7 | 185.6 | 33 |
| 3 | 4 | 1023 | 4092 | 12.3 | 15.3 | 29.5 | 100.6 | 10 |
| 1 | 8 | 1215 | 9720 | 18.2 | 21.5 | 34.8 | 133.6 | 15 |
| 2 | 8 | 1584 | 12672 | 23.9 | 29.9 | 44.3 | 95.4 | 34 |
| 3 | 8 | 1552 | 12416 | 23.4 | 29.7 | 41.5 | 118.3 | 31 |

One run of a size decides if it fits. One bad run therefore caps the search result. This can explain the low value
for 4 threads in run 3. The cause was not recorded.

## Long runs (1 200 000 steps, 60 s)

One run per thread count, at the median size of the three searches. The limit of 0.1 % is 1200 overruns.

| threads | nodes per thread | total nodes | p50 | p99 | p99.9 | max | overruns | share | within 0.1 % |
|---|---|---|---|---|---|---|---|---|---|
| 1 | 2384 | 2384 | 21.5 | 34.3 | 53.9 | 1991.9 | 2349 | 0.196 % | no |
| 2 | 1914 | 3828 | 18.7 | 28.2 | 46.7 | 2298.7 | 836 | 0.070 % | yes |
| 4 | 2049 | 8196 | 24.9 | 31.1 | 54.7 | 2158.9 | 1635 | 0.136 % | no |
| 8 | 1552 | 12416 | 23.3 | 30.5 | 60.0 | 2226.2 | 1804 | 0.150 % | no |

The longest step in each run was 1.99 to 2.30 ms, which is 40 to 46 steps of 50 us.

## Environment

| item | value |
|---|---|
| machine | Apple M5 Max, 18 cores (`sysctl` names 6 "Super" and 12 "Performance") |
| host | macOS 27.3.1 |
| container host | Docker Desktop 4.98.0, engine 29.9.2 |
| VM | linuxkit arm64, kernel 7.0.14-linuxkit, 16 vCPUs, `MemTotal` 49243244 kB |
| compiler | rustc 1.99.1, release profile, `opt-level = 3` |
| date | 2026-12-25 |

The measured code is the git tree `491e951d560b` (`qa/bench/emt`) and the blob `7f416a4fa0d8`
(`src/power/lu.rs`). `git rev-parse <commit>:<path>` prints these ids for any commit.

No container ran on the machine just before or just after each run. The host was not idle: the one-minute load
average at those times was 2.57 to 6.40. Other work shared the machine. The load during a run was not sampled.

## Limits

- There is no real-time kernel. A VM on a laptop gives no real-time guarantee.
- The max values probably show mostly the VM and macOS. This was not measured separately. In the search table, the
  search rule itself keeps p99.9 at 50 us or less.
- vCPUs can move between the two core types of the Mac. The container cannot stop that.
- The CPU is not a Cortex-A78AE. The Mac cores are much faster, by a factor that was not measured. **Do not scale
  these numbers to the Jetson.**
- A radial ladder is the best case for a sparse solve. A meshed three-phase network costs more.
- The allocations in each solve can add jitter. Their effect was not measured.
- There is no three-phase coupling, switch, saturation, machine, converter, line loss or analog I/O.

## Jetson run list

**Every command in this section is unverified. None has run on the board.**

1. **Before the board goes offline**, record the software, install the tools and the toolchain, and build from the
   repo root. Also get the PREEMPT_RT kernel for that JetPack now (package name unverified), but do not install it
   yet. The three components are the ones that `rust-toolchain.toml` names.

    ```bash
    cat /etc/nv_tegra_release; uname -a; sudo nvpmodel -q
    sudo apt-get install rt-tests stress-ng
    rustup toolchain install 1.99.1 --profile minimal -c rustfmt -c clippy -c llvm-tools-preview
    cargo build --release --manifest-path qa/bench/emt/Cargo.toml
    ```

2. Add `isolcpus=1-8 nohz_full=1-8 rcu_nocbs=1-8` to the kernel command line and reboot. Then set the power mode,
   the clocks and the real-time limit. The default limit throttles a spinning `SCHED_FIFO` thread.

    ```bash
    sudo nvpmodel -m 0 && sudo jetson_clocks
    sudo sysctl kernel.sched_rt_runtime_us=-1
    ```

3. Run the search of step 6 once on the stock kernel. Keep the output.

4. Install the PREEMPT_RT kernel. Do step 2 again on it. Use this kernel for all of the steps below.

5. Measure the floor of the kernel. Stop it with Ctrl-C.

    ```bash
    sudo cyclictest -m -p 90 -t 8 -a 1-8
    ```

6. Search for the size. Each size runs for 60 s, and no overrun is allowed.

    ```bash
    sudo chrt -f 80 ./qa/bench/emt/target/release/emt --cpus 1,2,3,4,5,6,7,8 --mlock --allow 0 --steps 1200000
    ```

7. Run the largest size that fits for one hour, with CPU and memory load on the other cores. Replace `T` with the
   thread count and `N` with the nodes per thread from step 6. Keep all output.

    ```bash
    taskset -c 0,9-11 stress-ng --cpu 3 --vm 1 --vm-bytes 1G --timeout 3700s &
    sudo chrt -f 80 ./qa/bench/emt/target/release/emt --cpus 1,2,3,4,5,6,7,8 --mlock --allow 0 \
      --threads T --nodes N --steps 72000000
    ```

8. Run DPsim and the GPU kernel on the same network, when they exist.

## GPU plan (not built)

- One persistent CUDA kernel that never returns to the host. The Arm cores and the GPU share LPDDR5 memory, so
  flags in pinned memory start and report each step.
- The subsystems run as a batch, with constant factors, level-scheduled or dense triangular solves, and the line
  rings in shared memory.
- First measure an empty handshake round trip. If its p99.9 is near 50 us, stop.
- A kernel launch for each step is not the design.

## DPsim plan (not built)

DPsim is a C++ simulator (MPL-2.0, not checked at the source). Build it on the board. Run its real-time mode on the same
feeder and ring. Compare node count and jitter. Which of its line models separates threads is unverified.
