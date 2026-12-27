# Tools

The command-line tools for operating a running range, and for checking a model before it runs. Each one has `--help`.

| Command | What it does |
|---|---|
| [`doctor`](#doctor) | Checks a range's plumbing and prints a fix per problem |
| [`top`](#top) | A live table of tags with value, age and staleness |
| [`probe`](#probe) | Query, read, write, watch, record and replay tags on a provider |
| [`log`](#log) | Changes logging on a running process |
| [`check`, `bench`, `explain`](#check-bench-and-explain-knowing-ahead-of-time) | Run, time and describe a model offline |
| `scpi` | Sends SCPI commands to an instrument (the field device's `<scpi-server>` or a real one); see [SCPI](field-device-scpi.md) |
| `watch` | Supervises a pushable firmware executable as the field device and restarts it when the firmware or config changes |
| `lesson` | Checks the guided lessons; see [Studio](studio.md#lessons) |
| `import-case` | Prints a MATPOWER or PYPOWER case (`.py` or `.m`) as a block diagram of power blocks |
| `bundle` | Packs a model into a copy of the executable: one file that is a provider |
| `completions` | Prints a shell completion script (`bash`, `elvish`, `fish`, `powershell` or `zsh`) |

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

The map is not the same as the points that Studio shows. The [Range view](studio.md#range) reads the points from the `config.xml` of each field device. It does not derive them from `infrastructures.yaml` or from the register counter (a follow-up, bead ferrofire-4g10).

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
seconds or on SIGINT/SIGTERM, and a rejected datagram adds nothing. To replay a recording into an offline model, turn each change of a
value into a `check --write tag=value@t`:

```
awk -F, 'NR==1{for(i=3;i<=NF;i++)h[i]=$i;next}{for(i=3;i<=NF;i++)if(h[i]!~/_stale$/&&$i!=""&&$i!=p[i]){print "--write";print h[i]"="$i"@"$2;p[i]=$i}}' run.csv |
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

## Log

`ferrofire log` switches logging on a running `run`, `pull-bridge`, `pypower` or `simulink` with no restart: each opens a private control socket (`<name>-<pid>.sock`, mode 0600, in `/run/ferrofire`, else `$XDG_RUNTIME_DIR/ferrofire`, else `/tmp/ferrofire-<uid>`; `$FERROFIRE_RUN_DIR` overrides; never on the network).
`ferrofire log [--pid N | --name NAME] status | on [--file PATH] [--level L] [--max-size 50M] [--keep 3] | off | level L [--for 10m] | tail [--level L]`.
The process is found automatically when only one is running. Files rotate at the size cap (default 50M, 3 kept). `level debug --for 10m` reverts by itself. `tail` streams live lines with no file (it can narrow the process level, not widen it).
Idempotent: `on` for the file already in use says `already logging to <path>` and touches nothing; `on --file OTHER` closes the old file; `off` when off says `already off`. Every command prints `ferrofire <name> (pid N): logging to <abs path | stderr>, level L`.
