# Field-device channels: one process with N Modbus servers vs N processes

*Raw runs: [results/fdchan/](https://github.com/adamsrnmsu/ferrofire/tree/main/docs/bench/results/fdchan) (summary in `summary.md` / `summary.csv` there). Harness, matrix and how to rerun:
[the fdchan README](https://github.com/adamsrnmsu/ferrofire/blob/main/qa/bench/fdchan/README.md). Chart data: [13-fd-channels.csv](../img/charts/13-fd-channels.csv).*

A field device often has to serve the same values on more than one channel: two control centres, a SCADA master and a historian, a
primary and a backup. ferrofire starts every `<comms>` child of `config.xml` (`start_comms`, `src/fd/config.rs`), so one process can run
several `<modbus-server>`s on different ports, all reading one tag store. Stock `bennu-field-deviced` cannot: its Modbus, DNP3 and BACnet
`DataHandler::handleServerTreeData` return inside the loop over the servers, and IEC 104 reads only the first, so a second server of the
same protocol is ignored without an error (`CommsModuleCreator.cpp`: "there can only be one "modbus-server" per field device"). With
stock, N channels of one protocol means N `bennu-field-deviced` processes, each with its own config, port and `--env` (the pid file is
`/var/run/<env>-bennu-field-deviced.pid`; without `--env` the second start exits "already running").

This bench measures what each way costs.

## What was measured

- **Stacks.** `ferrofire-1p`: one `ferrofire field-device` with N `<modbus-server>`s. `ferrofire-np`: N `ferrofire field-device`
  processes with one server each (a control: the same code split the way stock has to be, which separates the effect of the process
  count from the effect of the implementation). `stock-np`: N `bennu-field-deviced` v2026.11.03 processes with one server each
  (`ffc-stock-2026.11.03:22.04`, `qa/bench/stock_image.sh`).
- **Matrix.** 10, 50, 100 and 1000 tags x 2, 5 and 10 channels x 3 stacks x 3 reps = 108 runs; the stack that goes first rotates with the
  rep. Every channel maps every tag the same way. The tag layout is fdmicro's (a probe bit, one counter per datagram, then one binary in
  four and the rest analog input registers scaled 0..1000).
- **Provider.** The fdmicro scripted provider, copied into `qa/bench/fdchan`: the whole tag set every cycle as RADIO-framed UDP to
  `239.0.0.1:40000` (datagram v1 framing), every `WRITE=` answered `ACK=`. Main rate 10 Hz.
- **One container per device.** All N processes of a device run in one container; the harness shares its PID namespace and sums
  `utime+stime` and VmRSS over every process of the device. CPU is in percent of one core.
- **Phases**, all on every channel at once:
  - *idle* (15 s, no stream) and *stream* (15 s at 10 Hz, then 15 s at 100 Hz, no client): CPU and RSS.
  - *stream to register*: one tight FC2 poller per channel, 30 probe flips 0.3-0.6 s apart at 10 Hz; the delay from the send of the
    datagram carrying a flip to the first read on that channel that shows it, and the *spread*: for each flip, the latest channel minus the
    earliest.
  - *reads*: 1, then 4, clients per channel in tight loops of FC4 reads of min(100, input registers) registers for 5 s
    (7 registers at 10 tags, 36 at 50, 75 at 100, 100 at 1000).
  - *end state*: the stream stops; every register and bit on every channel is compared with the last cycle sent.
- **Sanity arm.** One stock process given the N-server config (`stock-1p`, 100 tags, N = 2, 5, 10, one run each).

Everything ran on Docker Desktop's Linux VM (18 vCPU, 64 GB; an Apple Silicon Mac), device and harness in separate containers on one
bridge network, ferrofire at commit 69ab0320 (branch `perf/fd-concurrent-reads`; the branch is one commit with the same code), run
from 2026-12-10 02:09 to 04:34 UTC. Tables are the median of the 3 reps. An earlier run at commit 1bb62ea (2026-12-08) is the "before"
for the read results below.

## Results

![CPU at 100 Hz, RSS, stream to register and read throughput (4 clients per channel), by tags, for 2, 5 and 10 channels](../img/charts/13-fd-channels.svg)

### Stock serves only the first server

With the 2-, 5- and 10-server config, one stock process served the stream on port 502 only; the harness found 1 of N channels live in
all three runs (`stock-1p_T100_N*_rep1.expected-fail.txt`). Every ferrofire and N-process run had all N channels live.

### CPU

Device CPU with the stream on and no client, percent of one core:

| tags | ch | 10 Hz ferrofire-1p | 10 Hz ferrofire-np | 10 Hz stock-np | 100 Hz ferrofire-1p | 100 Hz ferrofire-np | 100 Hz stock-np |
|---|---|---|---|---|---|---|---|
| 10 | 2 | 0.133 | 0.267 | 0.4 | 0.333 | 0.6 | 1.27 |
| 10 | 10 | 0.467 | 1.07 | 1.93 | 0.667 | 2.87 | 7.2 |
| 100 | 2 | 0.2 | 0.267 | 0.467 | 0.8 | 1.47 | 2.4 |
| 100 | 10 | 0.533 | 1.67 | 3 | 1.07 | 8.33 | 17.4 |
| 1000 | 2 | 0.733 | 1.33 | 1.8 | 4.73 | 9.4 | 14.1 |
| 1000 | 5 | 0.867 | 3.53 | 4.6 | 4.87 | 23.9 | 37.4 |
| 1000 | 10 | 1 | 7.53 | 10 | 5 | 52.9 | 98.8 |

One process parses each datagram once, whatever N is, so its CPU does not grow with the channel count. N processes each parse every
datagram, so CPU grows with N for both stacks. At 1000 tags, 100 Hz and 10 channels, ferrofire split into 10 processes uses 52.9 %
against stock's 98.8 %, and one process uses 5.0 %. So of the 20x difference between `ferrofire-1p` and `stock-np`, about 11x comes
from the process count and about 2x from the implementation.

Idle and stream CPU of ferrofire rose a little against the run at 1bb62ea. At 10 tags and 10 channels, `ferrofire-1p` idles at 0.467 %
(before: 0.067 %) and uses 0.667 % at 100 Hz (before: 0.2 %). `ferrofire-np` idles at 0.733 % (before: 0.467 %). The event log now has
a writer thread for each server that wakes every 20 ms, and we think this is the cause; we did not profile it. The rise is at most
0.7 percentage points per device. It is still below stock in every stream cell. Two idle cells are above stock by one 10 ms tick
(0.067 %): `ferrofire-1p` at 100 tags x 2 channels (0.2 against 0.133) and `ferrofire-np` at 1000 tags x 2 channels (0.2 against 0.133).
Stock idles at 0.13-1.13 %. The follow-up is a writer that sleeps while its queue is empty.

### Memory

RSS of all the device's processes, MB:

| tags | ch | ferrofire-1p | ferrofire-np | stock-np |
|---|---|---|---|---|
| 10 | 2 | 6.49 | 12.6 | 13.9 |
| 10 | 10 | 6.7 | 63.1 | 69.7 |
| 100 | 10 | 6.77 | 63.7 | 75.6 |
| 1000 | 2 | 7.71 | 14.8 | 24.9 |
| 1000 | 5 | 8.07 | 37.1 | 62.2 |
| 1000 | 10 | 8.65 | 74.3 | 124 |

One process stays at 6.5-8.7 MB from 2 to 10 channels. N processes cost about 6.3-7.4 MB each for ferrofire and 7-12 MB each for stock. RSS is 0-4 % lower than at 1bb62ea.

### Stream to register and channel spread

Milliseconds, 10 Hz stream, a tight poller on every channel; no flip was missed on any channel in any run:

| tags | ch | p50 ferrofire-1p | p50 ferrofire-np | p50 stock-np | p99 ferrofire-1p | p99 ferrofire-np | p99 stock-np | spread p50 ferrofire-1p | spread p50 ferrofire-np | spread p50 stock-np |
|---|---|---|---|---|---|---|---|---|---|---|
| 10 | 2 | 0.0602 | 0.073 | 0.101 | 0.117 | 0.125 | 0.157 | 0.0101 | 0.0113 | 0.0143 |
| 10 | 10 | 0.0919 | 0.211 | 0.335 | 0.165 | 0.516 | 0.684 | 0.0568 | 0.22 | 0.293 |
| 100 | 10 | 0.105 | 0.24 | 0.382 | 0.177 | 0.554 | 0.864 | 0.0561 | 0.272 | 0.368 |
| 1000 | 2 | 0.07 | 0.0917 | 0.128 | 0.121 | 0.229 | 0.241 | 0.009 | 0.0135 | 0.028 |
| 1000 | 5 | 0.0952 | 0.175 | 0.243 | 0.158 | 0.352 | 0.487 | 0.0415 | 0.124 | 0.16 |
| 1000 | 10 | 0.117 | 0.299 | 0.387 | 0.195 | 1.44 | 0.915 | 0.067 | 0.38 | 0.399 |

All three make a value visible within 0.39 ms at the median. With more channels the delay grows for every stack,
because the N tight pollers share the VM's cores with the device; it grows least for one process, where one update of the shared store
is visible on every channel at once, and the channels agree with each other about 5x more closely (spread 0.067 ms against 0.399 ms
for stock at 1000 tags and 10 channels). Separate processes each receive and apply the datagram on their own.

One result is worse than before. At 1000 tags and 10 channels, the p99 of `ferrofire-np` is 1.44 ms (reps 1.44, 1.09 and 1.66 ms), against 0.796
ms at 7759e407 and 0.915 ms for stock (reps 1.02, 0.86 and 0.91 ms). Its p50 is 0.299 ms, below stock's 0.387 ms. `ferrofire-np` is the
control arm, and in this run it runs each server on a `current_thread` runtime. The cause was the receive work for each tag, done in 10 processes at once: [#161](https://github.com/adamsrnmsu/ferrofire/pull/161)
fixed it later (see [End state](#end-state)). `ferrofire-1p` is 0.195 ms in
the same cell. Every other cell has `ferrofire-np` at or below stock for p50 and p99, except the spread at 10 tags x 5 channels
(0.0905 ms against 0.088 ms for stock, +3 %).

### Read throughput under load

Modbus FC4 reads per second, all channels together, and the p99 read latency in microseconds:

| tags | ch | 1 client/ch ferrofire-1p | 1 client/ch ferrofire-np | 1 client/ch stock-np | 4 clients/ch ferrofire-1p | 4 clients/ch ferrofire-np | 4 clients/ch stock-np | p99 4/ch ferrofire-1p | p99 4/ch ferrofire-np | p99 4/ch stock-np |
|---|---|---|---|---|---|---|---|---|---|---|
| 10 | 2 | 56,760 | 59,940 | 53,060 | 203,400 | 217,000 | 183,800 | 78 | 71.3 | 79.3 |
| 10 | 5 | 165,400 | 105,500 | 98,690 | 207,000 | 194,600 | 160,900 | 175 | 236 | 269 |
| 10 | 10 | 205,300 | 147,800 | 87,980 | 208,800 | 478,600 | 124,100 | 326 | 353 | 759 |
| 50 | 2 | 66,880 | 56,750 | 48,520 | 188,300 | 207,500 | 141,900 | 84.6 | 73.9 | 90.8 |
| 50 | 5 | 166,300 | 103,500 | 95,420 | 193,300 | 191,200 | 155,200 | 188 | 233 | 263 |
| 50 | 10 | 189,300 | 129,600 | 87,660 | 195,900 | 471,000 | 121,900 | 346 | 371 | 765 |
| 100 | 2 | 66,010 | 53,910 | 44,440 | 177,100 | 190,200 | 113,500 | 93.4 | 76.1 | 104 |
| 100 | 5 | 155,800 | 101,700 | 89,720 | 159,200 | 186,200 | 148,600 | 226 | 231 | 258 |
| 100 | 10 | 158,400 | 125,000 | 87,100 | 150,800 | 486,300 | 118,400 | 449 | 337 | 767 |
| 1000 | 2 | 68,370 | 50,380 | 36,130 | 164,000 | 175,900 | 90,450 | 103 | 78.5 | 128 |
| 1000 | 5 | 152,600 | 98,920 | 79,900 | 159,700 | 181,100 | 136,500 | 236 | 232 | 270 |
| 1000 | 10 | 158,500 | 117,100 | 85,820 | 154,300 | 480,300 | 116,000 | 438 | 300 | 759 |

**Before.** In the run at 1bb62ea, with four clients per channel and reads of 75 registers or more, one ferrofire process was the
slowest of the three. At 1000 tags and 10 channels it served 44,557 reads a second at 1,173 % CPU, where 10 stock processes served
121,363 at 653 % and 10 ferrofire processes 105,795 at 743 %. Stock had the lowest 4-client p99 at every size. Now, in that cell,
`ferrofire-1p` serves 154,262 reads a second (reps 154,262, 152,498 and 155,170) at 192 % CPU with a p99 of 438 us. `ferrofire-np`
serves 480,258 with a p99 of 300 us, and `stock-np` 115,979 with a p99 of 759 us.

**What changed in round 4, and why.** After the first fixes (one store lock for each read, and fewer runtime workers, see below),
`ferrofire-np` still had a p99 above stock's in 9 of 12 cells, and `ferrofire-1p` in one. We ran an ablation to find out why. It used
reads only (4 clients per channel), the median of 3 reps for each variant, and a `stock-np` reference measured in the same session.
It ran on a scratch `--reads-only` flag, so CPU there is the CPU of the read phase.

- The event log write on the runtime worker is the cause. With the log off, `ferrofire-np` at 1000 tags x 10 channels goes from 125,617
  to 490,600 reads a second with one worker.
- A wake-up of a writer thread for each log line (C1) was worse than writing inline: `ferrofire-np` at 10 tags x 2 channels fell to
  128,000 reads a second and 127 us, and `ferrofire-1p` at 1000 tags x 10 channels to 92,000 and 731 us.
- A writer thread that wakes every 20 ms and gets no wake-up from the requests (C2) keeps the gain: `ferrofire-np` at 1000 tags x 10
  channels serves 486,000 reads a second at 302 us, and the 1p and np small cells match the numbers with the log off.
- E1 formats the line straight into the writer's buffer. It adds a little.
- The worker count depends on the load, as the key clue suggested. Two workers help `ferrofire-np` at 1000 tags x 10 channels, but
  they hurt it at 10 tags x 2 channels (152,000 reads a second and 118 us) and the p99 at 100 tags x 5 channels. So a device with one
  server should not use the multi-thread pool.
- C2 with E1 meets the p99 and the reads per second of stock, measured in the same session, in all 6 stack-by-cell cells. Two cells are
  inside the stock noise of about 1 %: `ferrofire-np` at 100 x 5 (258.3 us against stock 256.0-258.1) and at 10 x 2 (78.8-79.9 us against
  stock 79.3-80.6). E2 runs a device with one server on a `current_thread` runtime and clears both with margin: 231.8 us against 258.1,
  and 72.7 us against 80.4, with the same reads per second. `ferrofire-1p` with the default 2 workers meets every cell: at 10 x 2 it
  is 77.9-79.0 us against stock's 79.3-80.6, and at 100 x 5 and 1000 x 10 it is far below stock.
- Limits of the ablation: the `stock-np` reference rows are the stock3 run for 100 x 5 and 10 x 2, and the average of stock0-3 for
  1000 x 10. The `ferrofire-1p` stack was not rerun for E2.

The code that came out of this is C2, E1 and E2. The device builds its runtime on the calling thread (`current_thread`) when it has one
server, and a `multi_thread` runtime with 2 workers when it has several; `TOKIO_WORKER_THREADS` still overrides both. A review also found
an unbounded log queue, which is now capped at 4 MiB.

**Costs of round 4.** A crash can lose up to 20 ms of log lines (before, no line was lost after `write(2)` returned). A blocking call in
any task of a device with one server would stall that whole device. The scan runs on its own thread, so nothing blocks today.

**Earlier causes (the first fixes).** A profile (`perf` with all CPUs sampled, and `strace -c`, in a privileged container) showed three
causes.

1. The store lock. The tag store is one `Arc<Mutex<Inner>>` (`src/fd/store.rs`), and the Modbus server's `words()` and `bits()`
   (`src/fd/proto/modbus/device.rs`) took it once per register. A 100-register read took the lock 100 times while 40 connections
   contended, and every unlock did a futex wake. At 1000 tags and 10 channels, `words()` was 55 % of the device's samples, and
   `futex_wake` and `futex_wait` were 32 % and 11 %. The fix is `Store::get_f64s` and `Store::get_bools`, which take the lock once
   for the whole request. In an experiment that changed only this, `ferrofire-1p` went from 43,000 to 101,000 reads a second, and
   its CPU fell from 1,200 % to 660 %, the same as `ferrofire-np`. The lock was the whole gap between one process and N processes.
2. The runtime. The default tokio `multi_thread` runtime starts one worker per core (18 here) in every process. Every request wakes
   or steals work across threads, which costs kernel time: at 10 tags and 2 channels, ferrofire made 2.2 futex calls and 0.8
   `epoll_pwait` calls per request, and stock made 0.004 and 0.08. Kernel time was 83 % of the ferrofire device's samples, while user
   time per request was about the same as stock. Round 4 settled the worker count (see above).
3. The event log. Every request wrote a log line: `log()` formats it, stamps it with `localtime_r`, takes the per-server `Mutex`, then
   does `write(2)` and a flush. The bench config has no `<event-logging>`, so the default `modbus-server.log` is used and the log is
   always on. At 10 tags and 2 channels, turning the log off gains only 10 %. At 1000 tags and 10 channels, it gains 10x (105,000 to
   1.0 million reads a second for `ferrofire-np`). The cause of the 10x is not fully explained: `perf` shows `EventLog::log` at
   about 9 % of worker samples, so a lock convoy on the log mutex is the likely reason.

**Against the acceptance criteria** (four clients per channel, median of 3 reps, same run as `stock-np`):

- Reads per second: met. Both `ferrofire-1p` and `ferrofire-np` are above `stock-np` in all 12 cells (smallest margins: `ferrofire-1p`
  +7.1 % at 100 x 5, `ferrofire-np` +18.1 % at 10 x 2).
- p99: met. Both stacks are at or below `stock-np` in all 12 cells. The thinnest margin is `ferrofire-1p` at 10 tags x 2 channels:
  78.0 us against 79.3 us (-1.6 %). Its three reps are 78.0, 78.1 and 77.8 us, and stock's are 80.3, 79.3 and 77.2 us, so one stock
  rep is below one `ferrofire-1p` rep and the margin is inside the noise of the stock arm (about 4 % between reps in this cell). At 100
  x 5 the margin is -12.3 % (`ferrofire-1p`) and -10.4 % (`ferrofire-np`).
- CPU under four clients: `ferrofire-1p` uses 188-199 % in every cell, and stock 199-648 %. `ferrofire-np` uses up to 826 % at 1000
  x 10 (stock 648 %), because it now serves 4x more reads.
- 1-client reads: `ferrofire-1p` and `ferrofire-np` are above stock in every cell. Against the run at 1bb62ea, `ferrofire-1p` is 0.97x or
  better in every cell, and its 1-client p99 is lower in every cell. The 1-client p99 of `ferrofire-1p` is 1-2 % above stock at 10 x 2
  (55.0 against 54.4 us) and 50 x 2 (56.5 against 55.5 us), and below stock everywhere else.
- RSS and spread: RSS is lower than before. The spread of `ferrofire-1p` is the best of the three in every cell.

**What still fails or is worse than before.**

- `ferrofire-np` p99 of stream to register at 1000 tags x 10 channels: 1.44 ms against 0.915 ms for stock (and 0.796 ms at 7759e407). No
  acceptance criterion names this, but it is a regression of the control arm. Fixed since by #161 (one lock and one clock read per
  datagram). Measured on 2026-12-25 in turns on one Mac, 150 flips a run, p99 per run: this commit 1.50 to 1.68 ms, the parent of #161
  1.46 to 1.63 ms, #161 0.75 to 0.83 ms, and `faec26c5` 0.67 to 0.86 ms. In a separate set `faec26c5` had 0.71 to 0.78 ms and stock 0.75 to 0.79 ms.
  The tables above are from before the fix and were not run again.
- Idle and stream CPU rose by up to 0.7 percentage points (see CPU). It is below stock in every stream cell, but two 2-channel idle cells
  are one tick above stock.
- The 1p p99 at 10 tags x 2 channels meets the criterion by 1.6 %, which is inside the noise of the stock arm. A repeat run could flip it.
- Mutation testing was not run for this change, because the mutator crashed in the build image at that time. That crash is fixed.

Stock N-process no longer has the best 4-client throughput or p99 in any cell.

### End state

Every register and bit on every channel matched the last cycle in all 108 runs, and no read returned an error.

## Summary

- One ferrofire process with N `<modbus-server>`s is the cheapest way to serve N channels: flat memory (under 9 MB) and flat CPU (5 %
  at 1000 tags and 100 Hz) from 2 to 10 channels, against 124 MB and 98.8 % for 10 stock processes, and the channels stay closest in
  step with each other.
- Stock needs one process per channel of a protocol; a config with more servers silently serves only the first.
- Under heavy concurrent reads of large blocks, one ferrofire process was the slowest of the three before the fixes (2.7x fewer reads
  than stock at 1000 tags x 10 channels). `ferrofire-1p` now serves 154,262 reads a second against 115,979
  for stock, at 192 % CPU against 648 %. The causes were the per-register store lock, one tokio worker per core, and the per-request
  event log write on the runtime worker. Both ferrofire stacks meet the read acceptance criteria (reads per second and p99) in all 12
  cells. The 1p p99 margin at 10 tags x 2 channels is 1.6 %.
- Not fully good: idle CPU rose by up to 0.7 points, and the stream-to-register p99 of `ferrofire-np` at 1000 tags x 10 channels is
  above stock's.

## Deviations and limits

1. The harness's clients ran on the same VM as the device and used several of its cores, so read throughput is a lower bound for every
   stack and the latency rise with N includes the pollers' own load; the comparison between stacks is like for like.
2. The host's 1-minute load average at run start was 1.9-6.6 on 18 vCPU (`host_load_start` in each `env.txt`). All 108 runs and the 3
   sanity runs ran once, with no failed run.
3. Modbus only. DNP3 was not run: a stock DNP3 outstation accepts one master and a second master needs a second process anyway.
4. Write-forward was not measured here; for a single channel see [Field device](field-device.md).
5. The provider and stream are the same for every stack; they are not stock's own provider bytes (see [Field device](field-device.md),
   deviation 2).
