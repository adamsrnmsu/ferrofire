# Tools

The command-line tools for operating a running range, and for checking a model before it runs. Each one has `--help`.

| Command | What it does |
|---|---|
| [`doctor`](#doctor) | Checks a range's plumbing and prints a fix per problem |
| [`top`](#top) | A live table of tags with value, age and staleness |
| [`probe`](#probe) | Query, read, write, watch, record and replay tags on a provider |
| [`blame`](#blame) | Says which write did it: replays a recorded run offline with each write left out in turn |
| [`margin`](#margin) | Says how many seconds are left to act after an event, for a person, an OPC script and an RTU |
| [`prove`](#prove) | Looks offline for one write to an RTU that breaks a safety rule, and prints that write |
| [`rewind`](#rewind) | Puts a running plant and its RTUs back up to 10 minutes |
| [`break`, `step`, `continue`](#break-step-and-continue) | Stops a running plant where a condition is true, and runs it step by step |
| [`log`](#log) | Changes logging on a running process |
| [`check`, `bench`, `explain`](#check-bench-and-explain-knowing-ahead-of-time) | Run, time and describe a model offline |
| `scpi` | Sends SCPI commands to an instrument (the field device's `<scpi-server>` or a real one); see [SCPI](field-device-scpi.md) |
| `watch` | Supervises a pushable firmware executable as the field device and restarts it when the firmware or config changes. With `--power` it also stops the device when its bus is dead; see [A device that loses power](field-device-config.md#a-device-that-loses-power) |
| `lesson` | Checks the guided lessons; see [Studio](studio.md#lessons) |
| `import-case` | Prints a MATPOWER or PYPOWER case (`.py` or `.m`) as a block diagram of power blocks |
| `bundle` | Packs a model into a copy of the executable: one file that is a provider |
| `completions` | Prints a shell completion script (`bash`, `elvish`, `fish`, `powershell` or `zsh`) |

These commands were not tried on a phēnix range yet: `blame`, `margin`, `prove`, `rewind`, `break` and `watch --power`. `blame`, `margin`
and `watch --power` were tried on small test plants, and the others on the local waterway demo. `rewind --fd`, `break --fd` and `blame collect`
need the control port of each RTU (`ferrofire field-device --control`). The start scripts of the waterway range do not set it yet.

The commands that start something (`run`, `field-device`, `studio`, `pull-bridge`, `pypower`, `simulink`, `groundtruth`, `template`) are described in [Frontends](frontends.md), [Studio](studio.md), [Pull-bridge](pull-bridge.md), [Templates](templates.md) and [Field devices](protocols.md).

![ferrofire top on the waterway range: live tag values, age, quality and trend, with a log pane](img/top.png)

*`ferrofire top` attached to the provider on the live waterway range. When the provider stops, every tag turns
`STALE` within the configured age ([screenshot](img/top-stale.png)).*

## Doctor

`ferrofire doctor [--server tcp://127.0.0.1:5555] [--listen udp://*;239.0.0.1:40000] [--seconds 3] [--json]` checks a range's plumbing
and prints a fix under every problem; exit status 1 if any check fails. It asks the provider's REP socket for its tags, listens on the
publish endpoint for `--seconds`, and reports: `provider` (QUERY answers), `multicast join`, `group` (the id the endpoint string hashes
to; the provider must be given the same string), `datagrams` arriving, `seq gaps` (loss from the `_ff.seq` run), `bystanders` (datagrams
for other groups reaching the socket: a switch flooding multicast, so IGMP snooping or a querier is missing), `clock skew` (this host
against the provider's `_ff.t`, warned past 1 s) and `stale tags` (the stale quality of [datagram v1](datagram-v1.md), judged
within the listening window). The provider exposes no ERR/drop counters, so none are read.

## Top

`ferrofire top` opens a live screen instead of log lines: a table of tags with value, age, `good`/`STALE`, and a short trend bar, over a log pane.
A value that just changed is bold yellow for a second. Keys: `/` filter (substring, or a glob with `*` `?`), `s` sort (name, oldest first, stale first),
`p` pause (the screen freezes, data keeps arriving), `l` log level shown, `q` quit. Three sources:

- **A local process** (default): `ferrofire top [--pid N | --name run]`. It uses the control socket of `ferrofire log` (same discovery and permissions): the `top`
  command streams the tags that changed since the last frame, at most 4 frames a second however fast the process publishes (800 tags at 100 Hz is about 4 small
  frames a second), and a `tail` connection fills the log pane. Only `ferrofire run` holds tag values; `pull-bridge`, `pypower` and `simulink` give the log pane only.
- **Datagrams from any host**: `ferrofire top --stream 'udp://239.0.0.1:40000' [--server tcp://provider:5555] [--tags a,b*]` joins the publish endpoint like `probe watch`
  (tags come from `--tags` or the provider's QUERY).
- **A field device**: `ferrofire top --fd tcp://127.0.0.1:1340` reads the control port of a field device (start the device with `--control`). It sends `QUERY=`, then `READ=` four times a second. It never writes.
  Add `--write` to send writes from the screen. Move with the arrow keys or `j` and `k`. Then:
  - `w` opens a prompt for the selected tag. A switch toggles when you press Enter. A number needs a finite number.
  - Enter checks the value. The screen then asks `write sp 60 -> 80 ? [y/N]`. Press `y` to send, or `n` or Esc to cancel.
  - `u` writes the last value back, with the same question.
  - `e` shows the history pane: each write with its state, and the tags that moved after an acked write. `repeat 3` marks a command
    that came three times for a value the tag already held.
  The `w` column marks the newest write of each tag: `..` queued, `ok` acked, `!!` rejected, `??` no reply. Each write goes to the
  device as `BY=<your login>;WRITE=tag:value`. An ack means the write is queued at the provider, not that the process moved.
  The `--stream`, `--replay` and local sources are read-only, and `w` says so.
- **An OPC UA server**: `ferrofire top --opc opc.tcp://127.0.0.1:4840/` shows the `Double` nodes in namespace 2 (the gateway of `ferrofire opc`). It reads them four times a second.
  A node gets a row at its first good value. After that, a Bad status sends no value, so the row turns stale, and the log pane shows the status once. Add `--write` for the same prompt as `--fd`.
  Each write goes to the server as a `Double`, under the application name `ferrofire-top`. A refusal such as `BadUserAccessDenied` shows in the log pane and on the status line.
  The `w` column and the history pane do not mark writes for this source.
- **A recording**: `ferrofire top --replay run.csv [--speed 4]` plays back a `probe record` CSV at its recorded pace. A cell the recording marks stale is not replayed, so the tag goes
  stale on the viewer's clock.

`--stale-after SECONDS` (default 2) is how long without an update makes a tag stale, the same for every source. `--once` prints the table and exits (`tag=value age=1.2s ok|STALE`,
or with `--json` one object per line), for scripts; with `--filter` it prints only the matches. On `--stream`, `--once` fails with an error rather than printing STALE rows when no value ever arrives (a silent stream has no values to show):
"provider unreachable" after about 4 s if the provider cannot confirm `--tags`, "no tags within 5s" if the stream stays silent.

## Ground-truth page

This is a small web page on the provider. To send ground truth to Elasticsearch or OpenSearch instead, see [Ground truth in Elasticsearch](ground-truth-elastic.md).

`simulinkgt` (a closed Go binary that served the Simulink solver's ground truth on `:8080`) is replaced by a page the provider itself serves.
It is off unless asked for:

```
ferrofire run model.yaml --gt-addr 0.0.0.0:8080 [--gt-stale-after 2]
simulinksolver --model model.yaml --gt-addr :8080      # the install name takes the same address
```

`GET /` is a small HTML table (one row per published tag: value, age in seconds, `STALE` once the age reaches `--gt-stale-after`, default 2 s; it
refreshes itself every 2 s). `GET /tags.json` is `{"stale_after":2,"tags":[{"tag":"lock.height","value":5.0,"age":0.012,"stale":false},...]}`
(a value that is not a number is `null`). Anything but GET is refused with 405. The page only reads the table `ferrofire top` already keeps
(one lock per publish cycle, copied and released before anything is rendered or written), so a slow or silent client cannot hold up the
engine tick: each connection has its own thread and 2 s timeouts, and at most 16 are served at once. The tag names are the provider's, so on a power-flow model it lists the `bus-N.voltage` family too.

!!! warning
    The page has no authentication. Bind it to a management address, not a routable one.

## Probe

`ferrofire probe` is the operator's view of a provider (the equivalent of bennu's `bennu-probe`). `--server` (default `tcp://127.0.0.1:5555`),
`--json` (one JSON object per line) and `--timeout-ms` go before or after the subcommand.

```
ferrofire probe query                          # the tag list
ferrofire probe read lock.height,lowergate.open
ferrofire probe write lowervalve.open=1 --confirm
ferrofire probe watch --listen 'udp://*;239.0.0.1:40000' [--tags a,b] [--stale-after 3]
ferrofire probe record --out run.csv [--tags a,b*] [--duration 60] [--listen ...] [--stale-after 3]
ferrofire probe diff --map rtus.yaml [--tolerance 0.01] [--cycles 1] [--every 1]
ferrofire probe play inject.yaml [--confirm] [--dry-run] [--keep-going] [--model m.yaml]
```

`diff` polls each RTU over Modbus/TCP and compares it with the provider's `READ`, to catch a tampered RTU, a man in the middle or a wrong
register map. The map is YAML, one entry per RTU, with the keys of bennu's `<modbus-server>` config:

```yaml
rtu-1:
  endpoint: 10.0.0.5:502
  unit: 0
  points:
    - {tag: lowerwater.height, kind: holding-register, address: 1, min: 0, max: 1000}   # scaled over [min,max] as the field device does
    - {tag: lowervalve.open, kind: coil, address: 0}
```

Each RTU gets one TCP connection, opened on its first read and reused for every read of every cycle (stock bennu opens and closes one per
read and leaks file descriptors); a failed read closes it and the next one reconnects. A point differs when the two values are more than
`--tolerance` (a fraction of `max - min`, default 0.01; coils span 1) apart. Only differences are printed, as `t=<unix> rtu=.. tag=.. reg=<kind>:<address> modbus=..
provider=.. delta=..` (or `--json`), and an RTU that cannot be read prints `error=..` for its first failing point that cycle. `--cycles N`
runs N comparisons `--every` seconds apart (default 1; `0` runs until SIGINT/SIGTERM, the blue-team monitor). It exits 1 if anything was
printed. The map is written by hand; maps in a SCEPTRE `config.xml` or `reg_addrs` are not read.

The map is not the same as the points that Studio shows. The [Range view](studio.md#range) derives the points of an `fd-server` host from the scenario, also before a `config.xml` exists. Its Sync tab does not use those points: it compares the `config.xml` of each field device with the provider.

`play` runs a script of timed writes (exercise injects): a YAML list of steps, each `at` seconds after the start (default 0, never
earlier than the step before) with a `write: tag=val[,tag=val]` (globs as in `write`) and an optional `wait_for: "tag >= 3"` (`>= <= == != > <`,
a number or `true`/`false`) that holds the step until the tag satisfies it (polled every 200 ms, fails after 60 s):

```yaml
- at: 0
  write: lowervalve.open=1
- at: 30
  wait_for: lowerwater.height >= 4
  write: lowervalve.open=0
```

It asks `[y/N]` once for the whole script unless `--confirm`, and every write prints the same audit line as `write`. The first step that
fails (an `ERR=` from the provider, a `wait_for` that times out) stops the run; `--keep-going` plays on and exits non-zero at the end.
`--dry-run` prints `dry run, at <t>s [once <cond>] would send WRITE=...` per step and sends nothing; `--model` checks every step first.

`record` listens like `watch` and writes a CSV with one row per publish cycle: `cycle,t,<tag>,<tag>_stale,..` (`t` is seconds since the
first datagram, `_stale` is 1 once a tag missed `--stale-after` cycles, cells are empty until a tag has a value). It stops after `--duration`
seconds or on SIGINT/SIGTERM, and a rejected datagram adds nothing. The last two columns, `_ff.start,_ff.start_stale`, are not a tag:
`_ff.start` is the unix time of `t` = 0 in seconds, by the clock of the provider, the same in each row. To replay a recording into an offline model, turn each change of a
value into a `check --write tag=value@t`:

```
awk -F, 'NR==1{for(i=3;i<=NF;i++)h[i]=$i;next}{for(i=3;i<=NF;i++)if(h[i]!~/_stale$|^_ff/&&$i!=""&&$i!=p[i]){print "--write";print h[i]"="$i"@"$2;p[i]=$i}}' run.csv |
  xargs ferrofire check models/waterway.yaml --steps 400
```

`read`, `write` and `watch`/`record --tags` accept globs (`*`, `?`) expanded against the provider's QUERY: `read 'bus-*.voltage'`,
`write --confirm 'valve-*.open=0'` (the value goes to every match). A glob that matches nothing is an error; plain names are
left to the provider (and its `did you mean`). Every QUERY probe makes is cached in `$XDG_CACHE_HOME/ferrofire/tags` (the last
provider queried), and `ferrofire completions <shell>` completes tag names from it after `probe read|write|watch`.

`read` and `write` surface the provider's `did you mean` errors. A request that times out is retried once (a write is not).
`write` asks `[y/N]` on stdin unless `--confirm`, and prints one audit line on stderr whether the provider accepted it or not:
`audit: write t=<unix ms> by=<user>@pid<N> server=<endpoint> points=a=1 result=ACK`.
`write --dry-run` prints `dry run, would send WRITE=...` and sends nothing (no question, no audit line). `write --model m.yaml` first checks
each value against the model: a binary tag takes `true`/`false`/`0`/`1`, an analog tag a number, and an analog input declared with
`min:`/`max:` must be inside them; the error names the limit. The provider enforces the same rules itself and answers
`ERR=Tag 'sp' value 11 is above its max 10`, so a probe without `--model` is still safe.
`watch`, `record`, `doctor` and `top --stream` bind the group's port with SO_REUSEADDR/SO_REUSEPORT, so they run on a host where a stock device already listens on it.
`watch` decodes datagram v1 and prints a line whenever a tag's value or stale flag changes: `lock.height=4.2 age=0 ok gaps=0`.
`age` is in publish periods (how far the tag is behind the newest `_ff.cyc`), `STALE` appears after `--stale-after` missed periods
(the value is held, not live; a silent stream ages by the clock, one measured publish period at a time, so the line still comes), `gaps` counts datagrams missing from the `_ff.seq` run. With no `--tags` it watches every tag
the provider has (`QUERY`).

## Check, bench and explain: knowing ahead of time

`ferrofire check MODEL.yaml [--steps N] [--dt S]` runs the model offline, with no network, and prints its snapshot at t=0 and after N steps. It is the first thing to run on a new model.

`ferrofire explain MODEL.yaml TAG` describes one tag from the model file: kind, defining expression, inputs, units and limits (see [Model format](model-format.md#units-and-explain)).

`ferrofire bench MODEL.yaml [--dt S] [--seconds N] [--json]` times the engine's whole tick (writes, step, snapshot,
format, chunk, send to a loopback sink) with no sleeping, once per event class: `cold` (the first tick), `steady`
(`seconds / dt` ticks), `toggle` (each writable binary tag flipped and back), `step` (each writable analog moved 10%
and back), `swing` (every writable analog together, 10 ticks and back) and `loads` (every second writable binary
tag named `load*` switched off together for 10 ticks and back, the large load swing). A class with nothing to write is left out;
tags a wire drives are listed under `refused writes`. It prints p50, p99 and max per class, the datagram size and the
largest lag a real-time engine would have built up, and exits 1 unless **max < 50% of dt, p99 < 25% of dt and no
non-converged step outside cold start**. A feeder with regulator or capacitor controls has one other limit: **p99 < 30%
of dt** (15 ms at a 50 ms step), because it is solved to a tighter tolerance (see [Model format](model-format.md#regulator-and-capacitor-controls)).
The max limit and the converged rule are the same. Run it on the machine the range will run on: the report names the host.
A model with `publish_full_rate` or `publish_slices` is benched as `run` publishes it (the full set spread, the slices every tick).

`check` also predicts a feeder model's worst tick on the host, before anything runs:
it times one refactor, one solver iteration, one derive and one publish tick (the slices and one full-set share) and prints
`Info: predicted worst tick X ms (P% of dt D)`, plus a `Warn:` above the p99 limit of the bench (25% of dt, or 30% with controls). The worst tick is `refactor + 30 * iteration +
derive + publish`: a typical busy tick, not an upper bound (it leaves out a dead-section search, restamps and the second
solve of a step where a control acts, and it always counts 30 iterations, where the 8500 needs at most 15), so it can sit below the
measured worst; `ferrofire bench` measures that.

## Blame

`ferrofire blame` says what each write of a recorded run did to the plant. It needs the model file, a log of the writes and a
`probe record` CSV of the same run:

```
ferrofire probe record --out run.csv --duration 600                  # during the run
ferrofire blame collect --fd tcp://10.1.0.11:1340 --map rtu-1.xml --trace run.csv > writes.jsonl
ferrofire blame --model model.yaml --log writes.jsonl --trace run.csv --metric 'max(tank.level)'
```

```
max(tank.level) = 5.7778 with all 3 writes. The replay matches the recording (worst: 0.00% of the range of a tag).
         t    without it    its effect  write
     0.000        2.7778       +3.0000  valve.open=0 (eve)
     3.000        5.7778       +0.0000  level.sp=9 (eve)
   300.000        9.5778       -3.8000  pump.run=false (eve)
```

The first write closed the valve and cost 3 m of level. The second one did nothing. The third one stopped the pump and saved 3.8 m.

It works in two steps:

1. It runs the model offline from its start with all the writes and compares each tag with the recording. If a tag is off by more
   than `--tolerance` (default 0.01, 1% of the range of the tag), it blames nothing, names the worst mismatch and exits with
   status 1. A value may be up to 2 s early or late, because a device sends a write at the end of its scan cycle.
2. It runs the model once more for each write, with that write left out, and prints the metric of that run and the change.

`--metric` is `max(tag)`, `min(tag)` or `last(tag)`, over the time of the recording. `--json` prints one JSON object.

The log has one JSON object on each line: `{"t": 300.0, "tag": "pump.run", "value": false, "by": "eve", "via": "modbus"}`. `t` is in
seconds since the recording began, and is below 0 for a write from before it. `tag` is the tag of the provider. `by` and `via` are optional.

What a result does not say:

- One write is left out at a time. Two writes that do harm only together, or that repeat each other, can each look harmless.
- The replay is checked only against what the recording shows. A model value that never mattered in the recording is not checked. For
  example, if the valve was closed the whole time, a wrong valve coefficient does not show.
- The recording and the replay must be of one run of the provider, from the start of the model. A provider that restarted is refused.
  A recording that spans a [`rewind`](#rewind) does not match the replay, so it is refused too.
- An RTU with `<logic>` or a `<ladder>` program writes in answer to the plant, so without one write it would have sent others. blame
  does not replay that logic. Give the config.xml of each RTU with `--fd-config`, and one with logic is refused.

`blame collect` makes the log from the write logs of the field devices (`LOG=` on the
[control port](field-device-config.md#the-control-port)). It never asks the provider. `--fd` and `--map` can be given many times.
`--map` is the config.xml of a device: it turns the names of the device into tags of the provider, and it is matched to the device by
its `<name>`. One with logic is refused here too. The log goes to stdout, and what it found goes to stderr:

- The clock offset of each device. It comes from the writes that show in the recording as a change of their tag to their value. If
  none shows, the offset is taken as 0. A recording from an older ferrofire has no start time, and then at least one write must show.
- A warning when the device lost writes (it keeps the last 256), when it started after the recording began, or when the `--map` file is not the one it loaded.
- The writes left out: refused, not answered, kept inside the device, made after the recording, or made before the provider of the
  recording started. A write of the last kind went to an earlier provider, for example in the drill before this one, and a device
  does not send it again. The recording shows when its provider started. A device keeps a write while no provider answers. So if the
  recording opens with the value of the last write from before it, that write stays in the log.

It cannot know of a write that another client sent to the provider directly. `blame` refuses the log when such a write mattered.

## Margin

`ferrofire margin` says how long there is to act after an event, before anything runs. You give it the model file, the event, the
limit that must hold and the action that must save it. With the config files of the range it also says who can act in time: a person
at the HMI, a script on the OPC UA server, or the logic of an RTU.

```
ferrofire margin model.yaml --event drain.open=0 --limit 'tank.level < 9.5' --action pump.run=false \
  --rtu rtu-1.xml --opc opc_gateway.json --hmi-poll 1
```

```
A person has 618.2 s to notice, decide and do pump.run=false.

drain.open=0: `tank.level < 9.5` breaks 672 s after it.
pump.run=false keeps it up to 621.9 s after the event. Done at 622 s, the limit breaks at 718.9 s.

left = last moment - worst delay of the layer
HMI person: 621.9 - 3.7 = 618.2 s left to notice, decide and act
    3.7 = publish 0.1 + HMI poll 1 + gateway poll 1 + gateway scans 0.5 + RTU command 1 + model step 0.1
OPC script: 621.9 - 2.7 = 619.2 s to spare: in time
    2.7 = publish 0.1 + gateway poll 1 + gateway scans 0.5 + RTU command 1 + model step 0.1
RTU logic: 621.9 - 1.2 = 620.7 s to spare: in time
    1.2 = publish 0.1 + RTU scan 1 + model step 0.1
```

The first line is the answer: the time that a person has left, that a person is too late, or that nobody can save the limit. The
rest is how it was found. Studio draws the same answer: see [Analyze: Safety](studio.md#analyze-safety).

The level needs 672 s to 9.5 m. The pump runs down for 100 s after it is stopped, so the last moment to stop it is 50 s earlier.

A number below 0 is shown as `too late`. For a person, a number above 0 is not yet a yes: you judge if it is enough time to notice
and decide. The limit comes from you too. ferrofire has none of its own.

| Option | What it is |
|---|---|
| `--event TAG=VALUE[@T]` | The write that starts it, at model time T in seconds (default 0) |
| `--limit 'EXPRESSION'` | What must stay true, in the [language of the model file](model-format.md) |
| `--action TAG=VALUE` | The write that must save the limit |
| `--rtu CONFIG.XML` | The config of an RTU, repeatable. Only the ones that can write the action tag count, and the slowest of them is taken |
| `--opc OPC_GATEWAY.JSON` | The config of the [OPC UA gateway](opc-gateway.md). Without it the HMI is taken to poll the RTU itself |
| `--hmi-poll S` | Seconds between two polls of the HMI |
| `--horizon S` | How far to look, default 3600 s (see below) |
| `--json` | Print one JSON object |

A layer that needs an option you did not give is `not judged`, and the line names the option. The event and the action are writes that
the provider would take.

How the last moment is found:

1. The model runs offline with the event only. The first model step on which the limit is false is the break. If there is none within
   `--horizon` after the event, the limit holds and nobody has to act.
2. The model runs again with the action at 21 moments, evenly spread from the event to the break. The action helps when the limit
   holds for `--horizon` more seconds after the break, so an action that only wins time does not count.
3. The gap before the first failure is halved until it is one model step. So the result comes from two runs: one with the action at
   the last moment, and one a step later. If the action fails even at the moment of the event, it does not help.

If the action helps again after the first failure, the output says that success is not monotonic in time. The last moment is then the one
before the first failure. A run of failures that lies between two of the 21 moments is not seen.

How the delay of a layer is added up. Each part is the worst case: the change comes just after that part looked.

| Part | Seconds | Person | OPC script | RTU logic |
|---|---|---|---|---|
| publish | `publish_rate` of the model, else 0.1. With `publish_full_rate` it is that period, because the all-tags endpoint sends each tag only once in it. An RTU whose `<input>` endpoints are all in `publish_slices` still hears each publish | yes | yes | yes |
| DNP3 refresh | 1 when the gateway polls an RTU over DNP3, or when there is no gateway and the RTU has a `<dnp3-server>`: the outstation takes over new values once a second | yes | yes | |
| gateway poll | `poll_interval` of the gateway file, for DNP3 rounded up to a whole second | yes | yes | |
| HMI poll | `--hmi-poll` | yes | | |
| gateway scans | 0.5: three scans of 0.1 s for a value on its way up, two for a write on its way down | yes | yes | |
| RTU scan, RTU command | `<cycle-time>` of the RTU: the next scan sends a write to the output, also when `<logic>` sets the same output. A command to an RTU with a `<ladder>` counts twice. The program overwrites a write to an output that it sets, so the command goes to a tag that it reads: one scan takes it in and the next one acts on it | yes | yes | once |
| model step | `dt` of the model | yes | yes | yes |

What a result does not say:

- The runs have the event and the action only. The logic of the RTUs is not in them. In the range, logic can act by itself, and it
  can overwrite what a person writes. A command to a tag that `<logic>` reads, in place of the output itself, takes one scan more.
- Time on the network, lost datagrams and a host that is down are not counted. Nor is the polling of the script itself.
- `RTU logic` is about time only. It does not look at whether the RTU has logic for this.
- `run --rate`, `run --full-rate`, `run --publish-tags` and `check --dt` change the times. margin takes the ones in the model file.
- An HMI that reads the RTU over IEC 61850 sees a value up to 0.25 s later. That is not counted.

## Prove

`ferrofire prove` looks for one write to an RTU that breaks a safety rule, before anybody makes that write. You give it the model
file, the config of each RTU and what must never be true. It runs the model, the logic and the ladder programs of the RTUs in one
process, with no sockets and no waiting, and tries each writable point at each scan.

```
ferrofire prove --model waterway.yaml --fd rtu-1.xml --fd rtu-2.xml \
  --never 'lowergate.open && uppergate.open' --for 60 --opc opc_gateway.json --export break.sh
```

```
One write is enough to make `lowergate.open && uppergate.open` true, at 33 of 60 moments. The more moments, the easier it is to attack.

The first one:
  rtu-2 dnp3-server analog-output 3 (uppergate.open) = 1 at 0 s
  true from 0.05 s on, for 1 s
  ferrofire opc write -u opc.tcp://GATEWAY:4840 'rtu-2.uppergate.open' 1

All the writes that do it:
  rtu-2 dnp3-server analog-output 3 (uppergate.open) = 1
    sent at 0 to 20 s (21 of 60 moments), true for 1 s
  rtu-1 dnp3-server analog-output 3 (lowergate.open) = 1
    sent at 41 to 52 s (12 of 60 moments), true for 1 s

Searched: 961 runs of 60 s. One without a write, then each of these writes at 0 to 59 s, every 1 s:
  rtu-1 dnp3-server analog-output 3 (lowergate.open): 0, 1
  ...
  rtu-2 modbus-server holding-register 40000 (uppergate.open): 0, 1 sent as 1.007095 (the provider refuses it)
```

The first line is the answer. To see which of two rules is easier to attack, run prove for each one and compare the moments, or let
Studio draw them under each other: see [Analyze: Safety](studio.md#analyze-safety).

The logic of rtu-2 shuts the gate again, but only on its next scan, so both gates are open for one scan. A check of the lower gate in
that logic does not help, because the logic still acts a scan too late. A check in the plant itself does: the model opens a gate only
while the other one is shut. With that, the answer is `none found`, followed by the same list of what was searched.

| Option | What it is |
|---|---|
| `--model MODEL.YAML` | The model file of the provider |
| `--fd CONFIG.XML` | The config of an RTU, repeatable |
| `--never 'EXPRESSION'` | What must never be true, in the [language of the model file](model-format.md). It uses the names of the inputs and states |
| `--for S` | Seconds of plant time in each run, from the start of the plant |
| `--every S` | Seconds between two moments at which a write is tried. The default is the shortest scan cycle of the RTUs |
| `--opc OPC_GATEWAY.JSON` | The config of the [OPC UA gateway](opc-gateway.md). It adds the `ferrofire opc write` line of a write that the gateway can send |
| `--export FILE.SH` | Write the first finding as a bash script that sends it to the RTU over Modbus/TCP or DNP3 |
| `--json` | Print one JSON object |

How the search goes:

1. The first run has no write. If the rule breaks in it, prove says so and stops.
2. Then each writable point gets one write in each run: 0 and 1 for a yes/no, else the `min` and `max` of the model, else the ends of
   the Modbus register. A point with none of these is listed under `Not searched`. So is a protocol that prove cannot read the points of.
3. A Modbus register has 65536 steps, so prove sends the nearest one that the provider accepts, and shows the value that is left.
4. A write waits in the RTU for the next scan, so moments closer than one scan find nothing new. A search of more than 20000 runs is
   refused. A search that takes long says on stderr how far it is.

The order of a run is the order of a running range: the provider takes the writes and publishes, the RTUs scan, and what they send
waits for the next step of the provider. The provider publishes as the model file says. With `publish_full_rate` the all-tags endpoint
sends each tag only once in that period, so an RTU there can hear a change that much later. An RTU whose `<input>` endpoint is in
`publish_slices` hears the tags of its slice on each publish, and no others.

Use the script on a test range only: `bash break.sh [HOST:PORT] [SECONDS TO WAIT FIRST]`. It needs only bash. A DNP3 RTU serves one
master at a time, so when the gateway is on it, use the `ferrofire opc write` line. The RTU asks for no
password.

What a result does not say:

- `none found` is about the writes in the list, at those moments, in that time. It is not a proof for all time. Two writes together
  are not tried, nor are values between the two ends.
- Only writes through an RTU are tried. The port of the provider and the [control port](field-device-config.md#the-control-port) have
  no password, and whoever reaches them can write past the RTU.
- All RTUs scan at the same moment in the run. In a range they do not, so a time can be off by one scan. Time on the network and lost
  datagrams are not in it.
- `run --rate`, `run --full-rate` and `run --publish-tags` change what the RTUs hear and when. prove takes the model file.
- An RTU that is a client of another device, or that is in a HELICS federation, is refused: what it would hear is not in the run.

## Rewind

`ferrofire rewind` puts a running plant back a number of seconds, together with the RTUs that work with it. The range then runs on
from there, so a drill can be tried again from the same moment. Start the provider with `--rewind`, and run the command on the
host of the provider:

```
ferrofire run model.yaml --rewind
ferrofire rewind 60 --fd tcp://10.1.0.11:1340 --fd tcp://10.1.0.12:1340
```

```
plant: held at 184.350 s
tcp://10.1.0.11:1340: back at 124.300 s
tcp://10.1.0.12:1340: back at 124.950 s
plant: back at 124.000 s, 0 waiting writes dropped
```

Each `--fd` is the [control port](field-device-config.md#the-control-port) of a field device whose config has
`<control rewind="true"/>`; see [Go back in plant time](field-device-config.md#go-back-in-plant-time). **Name every RTU that writes to
the plant.** An RTU that is left out remembers what it did after that moment, and sends its newer commands to the plant again.
Without `--fd`, only the plant goes back.

With `--rewind` the provider keeps one checkpoint per plant second for the last 10 minutes, and prints the most memory they can
take when it starts (0.3 MB for the waterway model). It also sends the plant time in each datagram and how many times it
went back, as `_ff.pt` and `_ff.back` ([datagram v1](datagram-v1.md#sequence-trailer)). Without the flag it does neither.

What happens, in this order:

1. Each device says how far it can go back. If one cannot go far enough, or does not answer, nothing changes and the command exits with status 1.
2. The provider stops the plant. It sends the last values again and again, so no receiver marks them stale.
3. Each device goes back to the same moment, and waits.
4. The provider goes back, drops the writes that wait in its queue, and runs on. Each device runs on when it hears that the plant went back.
5. The command waits until each device heard that. If one does not hear it in 30 s, the command prints an error with its name and exits with status 1.

- The plant lands on the last checkpoint that is at least SECONDS old, so it can go back up to 1 s more than asked. SECONDS is 1 to 600.
- A device knows only the plant times that it heard. If the provider publishes less than once per second, make SECONDS at least the
  publish period (`--rate`). With less, step 1 can refuse the rewind.
- Values, integrators, timers and noise are exactly as they were. The same writes at the same plant times give the same run again.
- Each line shows the plant time that host landed on. A device lands on its first scan from that moment on, so its time is up to one
  publish period and one scan cycle later. What it remembers is from before that scan.
- A device that fails after step 1 is an error with its name. The plant and the other devices go back all the same.
- If the command is stopped in the middle, the plant runs on from where it was. A device that went back already waits for 60 s, logs
  an error and runs on.
- The counters `_ff.seq` and `_ff.cyc` go on rising, and the [health tags](model-format.md#health-tags) do not jump.

What does not go back:

- A model with a distribution feeder, hardware or HELICS. `run --rewind` refuses it at the start and names the reason.
- The clocks of the hosts, the logs, and the write log of a device.
- What a protocol server or client remembers, such as DNP3 events that wait for the master, and external modules.
- Any host that is not a field device, such as an HMI or a historian. It sees the values change to the earlier ones.

The provider side works through the private control socket of [`ferrofire log`](#log). It is on the host of the provider only, never on
the network. `--pid` and `--name` pick a provider as they do for `log`; the default name is `run`.

## Break, step and continue

`ferrofire break` stops a running plant where a condition is true, and shows the plant next to its RTUs and gateway at that moment.
It needs no flag on `ferrofire run`. Run it on the host of the provider:

```
ferrofire break 'lock.height > 8.3 && uppervalve.open == 1' --fd tcp://10.1.0.11:1340 --opc opc.tcp://10.1.0.20:4840
ferrofire break --status
ferrofire step 20
ferrofire continue
```

| Command | What it does |
|---|---|
| `break 'EXPRESSION'` | Stops the plant after the first step that makes the expression true. The command returns at once and does not wait for the stop |
| `break --now` | Stops the plant now |
| `break --status` | Says whether the plant runs, is stopped or steps. For a stopped plant it also shows the writes that wait and the table |
| `break --clear` | Forgets the condition and the `--fd` and `--opc` hosts. A stopped plant stays stopped |
| `step N` | Runs exactly N model steps at the normal speed, then stops again and shows the table |
| `continue` | Lets the plant run on |

The expression has the [language of the model file](model-format.md), over any name in the model.

`break --status` after a stop (some rows left out):

```
stopped at 8.750 s: lock.height > 8.3 && uppervalve.open == 1
stops when: lock.height > 8.3 && uppervalve.open == 1 (true now, so it must be false once first)
writes that wait for the next step: uppervalve.open=false
tcp://10.1.0.11:1340: rtu-1: the provider answers, 0 writes queued
  write 1: var_O0=true by control over control: acked
opc.tcp://10.1.0.20:4840: opc
TAG                      MODEL     rtu-1  opc
lock.height              8.3       8.275  8.225
uppervalve.open          1         true   -
upperwater.height        15        -      -
```

- The time is the model time. The `MODEL` column has the values after the last step. Numbers are rounded to six digits.
- `--fd` is the [control port](field-device-config.md#the-control-port) of a field device, and `--opc` is an OPC UA server. Both can
  be given more than once. The provider reads them itself, once at each stop, and keeps what it read. So the provider's host must
  reach them. For an RTU you also see whether it can reach the provider, and its last five writes.
- A layer is always a little behind the plant, by up to one publish period and one scan cycle, and it is read a moment after the
  stop. That is the difference between the columns above.
- A row is a tag of the plant. An RTU tag stands in the row of the provider tag that its config maps it to. An OPC UA node stands
  in the row of the tag that its name ends with: `rtu-1.lock.height` is `lock.height`. Any other name has a row of its own.
- A new `break` with `--fd` or `--opc` replaces the hosts. Without them, the ones from before stay.

While the plant is stopped:

- The provider sends the same values every publish period, so no receiver marks them stale. It answers `QUERY` and `READ` as always.
- A write gets its `ACK` as always, and waits. The next step applies all waiting writes at once, as a normal tick does. Only the
  last write of each tag is kept, because a field device sends a command again every few seconds until it sees the value change.
- RTUs, control logic and HMIs run on. Their timers do not stop.
- [`rewind`](#rewind) works. The plant goes back, runs one step and is stopped there.

What to expect of the condition:

- It is checked after each step. If it is true already when you set it, the plant stops at once.
- After `continue`, it must be false once before it can stop the plant again.
- It does not end a `step` early. `break --now` does.
- There is one condition. A new one replaces it.

After `continue` the plant runs at one second per second again. It does not catch up the time it was stopped, and the
[health tags](model-format.md#health-tags) do not jump.

A plant with hardware or in a HELICS federation refuses all of this and names the reason: the devices and the other federates would
not stop with it. `run --no-hardware` works.

The commands use the private control socket of [`ferrofire log`](#log), which is on the host of the provider only. The control port of
a field device has no password, so keep it on a private network. `--pid` and `--name` pick a provider as they do for `log`; the default
name is `run`.

## Log

`ferrofire log` switches logging on a running `run`, `pull-bridge`, `pypower` or `simulink` with no restart: each opens a private control socket (`<name>-<pid>.sock`, mode 0600, in `/run/ferrofire`, else `$XDG_RUNTIME_DIR/ferrofire`, else `/tmp/ferrofire-<uid>`; `$FERROFIRE_RUN_DIR` overrides; never on the network).
`ferrofire log [--pid N | --name NAME] status | on [--file PATH] [--level L] [--max-size 50M] [--keep 3] | off | level L [--for 10m] | tail [--level L]`.
The process is found automatically when only one is running. Files rotate at the size cap (default 50M, 3 kept). `level debug --for 10m` reverts by itself. `tail` streams live lines with no file (it can narrow the process level, not widen it).
Idempotent: `on` for the file already in use says `already logging to <path>` and touches nothing; `on --file OTHER` closes the old file; `off` when off says `already off`. Every command prints `ferrofire <name> (pid N): logging to <abs path | stderr>, level L`.
