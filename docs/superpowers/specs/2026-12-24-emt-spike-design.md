# Real-time EMT spike: a nodal prototype on Arm cores

Bead: `ferrofire-ug9`. The question is how many electromagnetic-transient (EMT) nodes fit a 50 us step on a Jetson
AGX Orin. The board is not here. This builds the prototype, measures it on the Mac's Arm cores in the Linux
container, and writes the run list for the board.

## Goals

1. A small nodal EMT solver in Rust: trapezoidal R, L, C, series R-L, a source, and a lossless travelling-wave
   (Bergeron) line.
2. Checks against closed forms: RL and RC step, line delay and reflection.
3. Lines split the network into one subsystem per thread. The threaded result is bit identical to the serial one.
4. Measured: nodes per 50 us step on 1, 2, 4 and 8 threads, with step time percentiles and overrun counts.
5. A results page `docs/bench/emt.md` with the limits of the run, the Jetson run list, and the GPU and DPsim plans.

## Non-goals

- Any part of this in the `ferrofire` binary, its model format or its gates.
- GPU code and a DPsim build. Both are written down only.
- Three-phase coupling, switches, saturation, machines, converters, line losses, line lengths that are not a whole
  number of steps, analog I/O.
- A statement about real time on the Jetson. Nothing here runs on a real-time kernel or on a Cortex-A78AE.

## Decisions

1. **Own crate `qa/bench/emt`** with an empty `[workspace]`, like `qa/bench/client`, and no dependencies. The board
   needs only the pinned toolchain (`rust-toolchain.toml`, 1.99.1), installed before it goes offline. `Cargo.lock` is
   committed. The release profile has `panic = "abort"`, so a thread that panics cannot leave the others spinning.
2. **The product sparse LU, by path**: `#[path = "../../../../src/power/lu.rs"] mod lu;`. The file uses nothing from
   the crate. A path dependency on `ferrofire` would pull its whole tree. `G` is constant, so each subsystem calls
   `order` and `refactor` once and `Factors::solve` each step. `solve` allocates two vectors and the right hand side
   is a third. The measured times include this. `src/power/lu.rs` does not change.
3. **Norton sources only.** A source is `e(t)` behind a resistance `rs > 0`. No node is eliminated.
4. **Series R-L is one branch**, so a feeder section adds one node, not two.
5. **Lossless lines with a whole delay** `tau = m * dt`, `m >= 1`. There is no interpolation. A line of one step is
   the shortest that decouples two threads.
6. **One subsystem per thread, a spin barrier each step.** A sleeping barrier costs a wake-up that is large next to
   50 us. No subsystem runs ahead, although a line of `m` steps would allow it.
7. **Pin each thread** with `sched_setaffinity` through a one line `extern "C"` declaration (no crate). `taskset`
   alone is not enough on isolated CPUs. `mlockall` the same way. `SCHED_FIFO` comes from `chrt` outside. Each thread
   pins itself before its first spin. If the pin fails, that thread prints the line and calls
   `std::process::exit(2)`. A plain return would leave the other threads spinning at the barrier for ever.
8. **Paced run.** Step `k` starts at its tick. The measured time runs from the tick to the moment all threads are
   done. A time above `dt` is one overrun. The next tick is `max(tick + dt, now)`, so one long stall counts once.
9. **A size "fits" when overruns are at most `--allow` of the steps.** Default 0.001 (the VM has stalls it cannot
   avoid). The board run uses 0.
10. **No mutation gate.** `tools/mutate-changed.sh` lists `src/` and `third_party/` only. The closed form tests are
    the check.

## Model

Companion models, `v` across the element, `i` through it, `n` the step. Each is `i_n = g v_n + h_n`.

| Element | `g` | `h_n` |
|---|---|---|
| R | `1/R` | 0 |
| L | `dt/(2L)` | `i_{n-1} + g v_{n-1}` |
| C | `2C/dt` | `-(i_{n-1} + g v_{n-1})` |
| series R-L | `1/(R + 2L/dt)` | `g (v_{n-1} + (2L/dt - R) i_{n-1})` |
| source | `1/rs` | `-e_n / rs` |

Line with surge impedance `z` and `m` steps, end `k` (other end `j`):
`i_k,n = v_k,n / z + I_k,n` and `I_k,n = -(2 v_j,n-m / z + I_j,n-m)`. Each direction is a ring of `m + 1` slots of
`AtomicU64` (the bits of an `f64`): at step `n` the sender writes slot `n % (m+1)` and the receiver reads slot
`(n+1) % (m+1)`. The two never share a slot within a step, and the barrier orders the steps. A new ring is zero (a
line at rest).

The first state of each element (`v`, `i`) can be set, so a test can start a step response at `t = 0+`. A step
response started from all zeros is off by half a step. This state is the state before the first solve. Step response
tests count the first solve as `n = 1`. Line tests count it as step 0, so the first wave arrives at step `m`.

**Benchmark network.** Each subsystem is a radial feeder of `N` nodes: series R-L from node to node, C to ground at
every node, a load R at every tenth node, a sinusoidal source (`cos`, so `hz = 0` is DC and the first solve is at
`t = 0`) at node 0, and a line from its last node to node 0 of the next subsystem (a ring; one thread makes a ring of
one). Its matrix is nearly tridiagonal. This is the best case for a sparse solve, and the page says so.

The values are constants in the network builder, and the page prints them. They are chosen for the spike and do not
describe a real feeder: series R-L 0.1 ohm and 1 mH, C 1 uF, load 1000 ohm at nodes 9, 19, 29 and so on (from 0),
source 1 V peak at 60 Hz behind 1 ohm, line `z` 400 ohm and `m = 1`.

## Command

`emt [--threads 1,2,4,8] [--cpus 0,1,2,3,4,5,6,7] [--dt-us 50] [--steps 40000] [--allow 0.001] [--nodes N] [--mlock]`

`--cpus` is a comma list and thread `k` runs on its `k`-th entry. It defaults to every CPU the process may use
(`sched_getaffinity`). A given list is not checked against that default, because isolated CPUs are not in it.
Without `--nodes` it doubles and then bisects `N` for each thread count. With `--nodes` it runs that size once. It
prints one Markdown table row per thread count: threads, nodes per thread, total nodes, p50, p99, p99.9 and max in
us, overruns, steps.
Percentiles are nearest rank. The 0 node row has `-` for the times and the overruns. `--nodes` and the search stop
at 1048576 nodes per thread, `--steps` at 1e8, and `--dt-us` is from 0.001 to 1e6.

`make emt` runs format check, clippy and tests of the crate in the container. `make emt-bench ARGS="..."` runs the
release build (Linux only: the affinity and memory lock calls are Linux calls). Neither is part of `make check`.

## Errors

The command exits 2 with one line on: an unknown or unreadable argument (also a CPU listed twice, or 1024 and
above); more threads than CPUs in the list (spin threads would share a core); `sched_setaffinity` or `mlockall`
refused (see decision 7), or a step thread that cannot start (a small memlock limit with `--mlock`).
When no size fits, that is a result, not an error: a row with 0 nodes and exit 0. The library returns `Err` for a singular matrix, a value that is not finite and positive,
and a line delay that is not a whole number of steps from 1 to 1e6.

## Tests

In the crate (`cargo test --manifest-path qa/bench/emt/Cargo.toml`). `E` source, `R`, `L`, `C` as named.

- **RC step** (source `rs = R`, C to ground, start `v = 0`, `i = E/R`):
  `v_n = E (1 - a^n)`, `a = (2RC - dt)/(2RC + dt)`, to 1e-12. Against `E (1 - exp(-t/RC))` the error falls about
  4 times when `dt` halves.
- **RL step** (L to ground, start `v = E`, `i = 0`): `i_n = (E/R)(1 - a^n)`, `a = (2L - R dt)/(2L + R dt)`, same two
  checks.
- **Series R-L** to ground from a source with small `rs`, start `v = E`, `i = 0`: the RL step form with `R + rs` in
  place of `R`, so the final current is `E/(rs + R)`.
- **Line, matched**: `rs = load = z`. The load is 0 before step `m` and `E/2` from step `m`.
- **Line, reflections**: `rs != z`, load `R != z` and open (no load). The lattice diagram values between the
  arrival times `m, 3m, 5m`, to 1e-9. `m = 1` and `m = 7`.
- **Threads**: a ring of 4 subsystems for 1000 steps, serial and on 4 threads, all node voltages bit identical.
- **Errors**: one case for each library error.

## Stages

1. Elements, subsystem solve and lines, serial, with the closed form tests.
2. Threads, barrier, pinning, pacing, the command and the make targets.
3. Mac measurement, `docs/bench/emt.md`, mkdocs nav.

## Jetson run list (goes into the page; every command unverified until run on the board)

The order was corrected in stage 3: the tools and the build come first.

1. Before the board goes offline: record `/etc/nv_tegra_release`, `uname -a`, `nvpmodel -q`.
   `sudo apt-get install rt-tests stress-ng`.
   `rustup toolchain install 1.99.1 --profile minimal -c rustfmt -c clippy -c llvm-tools-preview` (the components
   that `rust-toolchain.toml` names; without them the first `cargo` call may try to download them). Then, from the
   repo root, `cargo build --release --manifest-path qa/bench/emt/Cargo.toml`. Get the PREEMPT_RT kernel for that
   JetPack (NVIDIA publishes one; package name unverified).
2. Kernel line `isolcpus=1-8 nohz_full=1-8 rcu_nocbs=1-8` and reboot. Then `sudo nvpmodel -m 0 && sudo jetson_clocks`
   and `sudo sysctl kernel.sched_rt_runtime_us=-1` (the default throttles a spinning FIFO thread).
3. Run the search of step 6 once on the stock kernel.
4. Install the PREEMPT_RT kernel and do step 2 again.
5. `sudo cyclictest -m -p 90 -t 8 -a 1-8` for the kernel's own floor.
6. `sudo chrt -f 80 ./qa/bench/emt/target/release/emt --cpus 1,2,3,4,5,6,7,8 --mlock --allow 0 --steps 1200000`
   (60 s a size).
7. Rerun the largest size that fits for one hour with a CPU and memory load on the other cores. Keep all output.
8. DPsim and GPU (below), on the same network.

## GPU and DPsim (written, not built)

- **GPU**: one persistent CUDA kernel that never returns to the host. Arm cores and GPU share LPDDR5, so a step is
  started and reported through flags in pinned memory. Subsystems run as a batch: constant factors, level scheduled
  or dense triangular solves, line rings in shared memory. First measure an empty handshake round trip; if its
  p99.9 is near 50 us, stop. Kernel launch per step is not to be tried as the design.
- **DPsim** (C++, MPL-2.0 as the bead says): build it on the board, run its real-time mode on the same feeder and
  ring, compare nodes and jitter. Which of its line models decouples threads is unverified.

## Risks

- A VM on a laptop has no real-time guarantee. Max probably mostly measures the VM and macOS; the search rule bounds
  p99.9. vCPUs may move between the Mac's two core types, and the container cannot stop it. Numbers vary between runs.
- The Mac's cores are much faster than an A78AE (factor unmeasured). The Mac numbers must not be scaled to the board.
- A feeder ladder understates the solve cost of a meshed three-phase network.
- The allocations in `Factors::solve` can add jitter. If the board run shows it, add a solve into a caller's buffer.
- A spin barrier with `SCHED_FIFO` on a shared core can hang the machine. The command refuses more threads than CPUs.
