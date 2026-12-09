# Field-device channels: one process with N Modbus servers vs N processes

*Raw runs: [results/fdchan/](https://github.com/adamsrnmsu/ferrofire/tree/main/docs/bench/results/fdchan) (summary in `summary.md` / `summary.csv` there). Harness, matrix and how to rerun:
[the fdchan README](https://github.com/adamsrnmsu/ferrofire/blob/main/bench/fdchan/README.md). Chart data: [13-fd-channels.csv](../img/charts/13-fd-channels.csv).*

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
  (`ffc-stock-2026.11.03:22.04`, `bench/stock_image.sh`).
- **Matrix.** 10, 50, 100 and 1000 tags x 2, 5 and 10 channels x 3 stacks x 3 reps = 108 runs; the stack that goes first rotates with the
  rep. Every channel maps every tag the same way. The tag layout is fdmicro's (a probe bit, one counter per datagram, then one binary in
  four and the rest analog input registers scaled 0..1000).
- **Provider.** The fdmicro scripted provider, copied into `bench/fdchan`: the whole tag set every cycle as RADIO-framed UDP to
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
bridge network, ferrofire at commit 1bb62ea. Tables are the median of the 3 reps.

## Results

![CPU at 100 Hz, RSS, stream to register and read throughput (4 clients per channel), by tags, for 2, 5 and 10 channels](../img/charts/13-fd-channels.svg)

### Stock serves only the first server

With the 2-, 5- and 10-server config, one stock process served the stream on port 502 only; the harness found 1 of N channels live in
all three runs (`stock-1p_T100_N*_rep1.expected-fail.txt`). Every ferrofire and N-process run had all N channels live.

### CPU

Device CPU with the stream on and no client, percent of one core:

| tags | ch | 10 Hz ferrofire-1p | 10 Hz ferrofire-np | 10 Hz stock-np | 100 Hz ferrofire-1p | 100 Hz ferrofire-np | 100 Hz stock-np |
|---|---|---|---|---|---|---|---|
| 10 | 2 | 0.07 | 0.13 | 0.40 | 0.27 | 0.53 | 1.3 |
| 10 | 10 | 0.07 | 0.73 | 2.2 | 0.20 | 2.7 | 7.9 |
| 100 | 2 | 0.13 | 0.27 | 0.40 | 0.73 | 1.4 | 2.3 |
| 100 | 10 | 0.13 | 1.1 | 3.2 | 0.73 | 8.3 | 18.3 |
| 1000 | 2 | 0.60 | 1.3 | 1.8 | 5.0 | 9.9 | 15.1 |
| 1000 | 5 | 0.67 | 3.3 | 4.8 | 4.9 | 26.2 | 38.5 |
| 1000 | 10 | 0.60 | 6.8 | 10.5 | 5.0 | 55.5 | 103 |

One process parses each datagram once, whatever N is, so its CPU does not grow with the channel count. N processes each parse every
datagram, so CPU grows with N for both stacks. At 1000 tags, 100 Hz and 10 channels, ferrofire split into 10 processes uses 55 %
against stock's 103 %, so of the 20x difference between `ferrofire-1p` and `stock-np`, about 11x comes from the process count and about
2x from the implementation. Idle CPU is under 0.5 % for every ferrofire run and 0.2-1.1 % for stock.

### Memory

RSS of all the device's processes, MB:

| tags | ch | ferrofire-1p | ferrofire-np | stock-np |
|---|---|---|---|---|
| 10 | 2 | 6.6 | 13.1 | 13.9 |
| 10 | 10 | 6.7 | 65.4 | 69.7 |
| 100 | 10 | 6.8 | 66.2 | 75.7 |
| 1000 | 2 | 7.8 | 15.3 | 24.9 |
| 1000 | 5 | 8.1 | 38.3 | 62.1 |
| 1000 | 10 | 8.6 | 76.5 | 124 |

One process stays at 6.6-8.6 MB from 2 to 10 channels. N processes cost about 6.5 MB each for ferrofire and 7-12 MB each for stock.

### Stream to register and channel spread

Milliseconds, 10 Hz stream, a tight poller on every channel; no flip was missed on any channel in any run:

| tags | ch | p50 ferrofire-1p | p50 ferrofire-np | p50 stock-np | p99 ferrofire-1p | p99 ferrofire-np | p99 stock-np | spread p50 ferrofire-1p | spread p50 ferrofire-np | spread p50 stock-np |
|---|---|---|---|---|---|---|---|---|---|---|
| 10 | 2 | 0.061 | 0.069 | 0.086 | 0.103 | 0.100 | 0.128 | 0.011 | 0.009 | 0.012 |
| 10 | 10 | 0.138 | 0.242 | 0.334 | 0.315 | 0.514 | 0.650 | 0.105 | 0.239 | 0.292 |
| 100 | 10 | 0.143 | 0.267 | 0.348 | 0.301 | 0.572 | 0.745 | 0.111 | 0.255 | 0.369 |
| 1000 | 2 | 0.065 | 0.070 | 0.115 | 0.107 | 0.111 | 0.191 | 0.013 | 0.011 | 0.025 |
| 1000 | 5 | 0.089 | 0.161 | 0.226 | 0.211 | 0.298 | 0.475 | 0.044 | 0.114 | 0.162 |
| 1000 | 10 | 0.164 | 0.283 | 0.348 | 0.363 | 0.685 | 0.869 | 0.134 | 0.292 | 0.368 |

All three make a value visible within 0.35 ms at the median. With more channels the delay grows for every stack,
because the N tight pollers share the VM's cores with the device; it grows least for one process, where one update of the shared store
is visible on every channel at once, and the channels agree with each other 2-3x more closely (spread 0.11-0.13 ms against 0.29-0.37 ms
for stock at 10 channels). Separate processes each receive and apply the datagram on their own.

### Read throughput under load

Modbus FC4 reads per second, all channels together, and the p99 read latency in microseconds:

| tags | ch | 1 client/ch ferrofire-1p | 1 client/ch ferrofire-np | 1 client/ch stock-np | 4 clients/ch ferrofire-1p | 4 clients/ch ferrofire-np | 4 clients/ch stock-np | p99 4/ch ferrofire-1p | p99 4/ch ferrofire-np | p99 4/ch stock-np |
|---|---|---|---|---|---|---|---|---|---|---|
| 10 | 2 | 57,703 | 55,545 | 52,319 | 128,031 | 110,619 | 188,723 | 150 | 172 | 72 |
| 10 | 10 | 120,463 | 90,949 | 90,703 | 109,123 | 107,778 | 128,378 | 822 | 1,254 | 734 |
| 50 | 10 | 117,056 | 90,357 | 90,077 | 106,405 | 104,771 | 125,417 | 834 | 1,246 | 738 |
| 100 | 5 | 101,653 | 101,141 | 92,981 | 76,595 | 123,646 | 152,745 | 692 | 546 | 248 |
| 100 | 10 | 99,685 | 90,471 | 89,016 | 63,575 | 105,614 | 123,246 | 1,536 | 1,230 | 748 |
| 1000 | 2 | 70,550 | 45,815 | 35,475 | 84,099 | 98,179 | 89,659 | 223 | 183 | 120 |
| 1000 | 5 | 88,180 | 97,524 | 83,073 | 50,873 | 121,294 | 140,723 | 1,020 | 541 | 257 |
| 1000 | 10 | 72,563 | 90,085 | 88,346 | 44,557 | 105,795 | 121,363 | 2,145 | 1,219 | 752 |

With one client per channel the single process is as fast as or faster than N processes up to 100 tags. With four clients per channel
and reads of 75 registers or more, it falls behind: at 1000 tags and 10 channels it serves 44,557 reads a second at 1,173 % CPU, where
10 stock processes serve 121,363 at 653 % and 10 ferrofire processes 105,795 at 743 %. The three reps agree within 3 % (43,965,
44,556, 45,867). Using more CPU for fewer reads points at contention, not work. A likely cause, not yet confirmed by a profile: the tag
store is one `Arc<Mutex<Inner>>` (`src/fd/store.rs`), and the Modbus server's `words()` and `bits()` (`src/fd/proto/modbus/device.rs`)
look up each register separately, taking that lock once per register, so a 100-register read takes it 100 times while 40 connections
contend for it. Split into N processes, each has its own store and lock, which is why `ferrofire-np` does not show it. Taking the
lock once per request would remove most of it.

Against both ferrofire arms, stock N-process has the lowest 4-client p99 at every size and the highest 4-client throughput at every
size except 1000 tags x 2 channels.

### End state

Every register and bit on every channel matched the last cycle in all 108 runs.

## Summary

- One ferrofire process with N `<modbus-server>`s is the cheapest way to serve N channels: flat memory (under 9 MB) and flat CPU (5 %
  at 1000 tags and 100 Hz) from 2 to 10 channels, against 124 MB and 103 % for 10 stock processes, and the channels stay closest in
  step with each other.
- Stock needs one process per channel of a protocol; a config with more servers silently serves only the first.
- Under heavy concurrent reads of large blocks, one ferrofire process is the slowest of the three (2.7x fewer reads than stock at
  1000 tags x 10 channels). The per-register lock of the shared store is the likely cause.

## Deviations and limits

1. The harness's clients ran on the same VM as the device and used several of its cores, so read throughput is a lower bound for every
   stack and the latency rise with N includes the pollers' own load; the comparison between stacks is like for like.
2. The host's 1-minute load average at run start was 2-7 on 18 vCPU (`host_load_start` in each `env.txt`).
3. Modbus only. DNP3 was not run: a stock DNP3 outstation accepts one master and a second master needs a second process anyway.
4. Write-forward was not measured here; for a single channel see [Field device](field-device.md).
5. The provider and stream are the same for every stack; they are not stock's own provider bytes (see [Field device](field-device.md),
   deviation 2).
