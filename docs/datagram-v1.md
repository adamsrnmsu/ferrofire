# ferrofire datagram v1

How a ferrofire provider publishes state to RTUs (field devices): one UDP datagram per chunk, usually multicast. ferrofire owns this
wire. The bytes are **wire-compatible with libzmq `udp_engine.cpp` 4.3.x RADIO/DISH, verified against stock bennu** (`Subscriber.cpp`
joins a DISH on the group below), so stock field devices and `bennu-probe` keep working, and nothing in ferrofire depends on libzmq's
DRAFT RADIO/DISH API. The request path (`QUERY`/`READ`/`WRITE`) is plain libzmq REQ/REP, a stable API, and is not part of this page.

## Datagram

```
+---------------+-----------------+------------------------------------------+
| u8 group_len  | group (ASCII)   | body (ASCII, ends with one NUL)          |
+---------------+-----------------+------------------------------------------+
  1 byte          group_len bytes   rest of the UDP payload
```

- `group_len` is at most 15 (libzmq's DRAFT `ZMQ_GROUP_MAX_LENGTH`).
- The body is `tag:value,` points back to back, then the trailer (below), then `\0`. Values are decimal (`5`, `0.25`, `-0.0000003`) or
  `true`/`false` for binaries. Tag names never contain `:` or `,`.
- A number is Rust's `Display` of an `f64`: the shortest text that parses back to the same bits, never an exponent (`-0.0000003`, not
  `-3e-7`; `1e300` is a 1 followed by 300 zeros), `-0` for negative zero. A NaN or infinite analog is not published. The last finite value of that tag is sent in its place
  (0 before the first one), in the datagram and in a `READ` reply alike. So do `simulinksolver` shared memory and HELICS
  publications. The model keeps the real value, and hardware outputs do not write it. The provider logs one warning when a tag
  stops being finite and one line when it is finite again. This is a wanted difference from stock bennu, which publishes
  `nan` and `inf` as text. A `Receiver` still skips such a point (rule table below), and a `WRITE` of `nan` or `inf` is refused.
- A datagram never exceeds **1400 bytes of body**, so UDP, IP and group headers fit a 1500 B Ethernet frame without fragmentation.

## Group (the part that is easy to get wrong)

`group = lower-hex(H(endpoint))` with its **last hex digit dropped**, where `H` is libstdc++'s `std::hash<std::string>` (`_Hash_bytes`,
64 bit) and the hex has no leading zeros. The digit is dropped because bennu's `endpoint.hash()` fits the 15 byte group limit that way.
`endpoint` is the publish endpoint string with the interface part removed: `udp://10.1.1.2;239.0.0.1:40000` and
`udp://*;239.0.0.1:40000` both hash `udp://239.0.0.1:40000`. The publisher and every subscriber of one stream must therefore be given
the same endpoint string (a stock field device's `<input><endpoint>`).

`_Hash_bytes(p, len, seed = 0xc70f6907)`, all arithmetic modulo 2^64, `mul = 0xc6a4a7935bd1e995`, `shift_mix(v) = v ^ (v >> 47)`:

```
hash = seed ^ (len * mul)
for each full 8-byte word w (little endian):  hash = (hash ^ (shift_mix(w * mul) * mul)) * mul
if len % 8 != 0: w = the remaining bytes as a little endian integer; hash = (hash ^ w) * mul
return shift_mix(shift_mix(hash) * mul)
```

Test vector (checked by `tests/bennu.rs` and by `tools/wireshark/test.sh`, which hashes in Python):

| | |
|---|---|
| endpoint | `udp://239.0.0.1:40000` |
| `H(endpoint)` | `0x54386972605942ba` |
| group | `54386972605942b` (15 chars) |
| datagram, seq 7, cycle 3, t 1234567890 | `0f` + `"54386972605942b"` + `"sim.t:0.1,lock.height:5,lowervalve.open:0,_ff.seq:7,_ff.cyc:3,_ff.t:1234567890,"` + `00` |

Hex: `0f35343338363937323630353934326273696d2e743a302e312c6c6f636b2e6865696768743a352c6c6f77657276616c76652e6f70656e3a302c5f66662e7365713a372c5f66662e6379633a332c5f66662e743a313233343536373839302c00`

The same points one cycle later, from a provider that runs with `--rewind` and went back once, at plant time 12.5 s:
`..._ff.seq:8,_ff.cyc:4,_ff.t:1234567990,_ff.pt:12.500,_ff.back:1,` + `00`

Hex: `0f35343338363937323630353934326273696d2e743a302e312c6c6f636b2e6865696768743a352c6c6f77657276616c76652e6f70656e3a302c5f66662e7365713a382c5f66662e6379633a342c5f66662e743a313233343536373939302c5f66662e70743a31322e3530302c5f66662e6261636b3a312c00`

## Chunking

One publish cycle is the whole tag list in model order, split into datagrams of whole points (a point is never cut). The tag part of a
chunk is at most `1400 - 96` bytes; the 96 reserved bytes hold the trailer, whose worst case (three 20 digit values) is 85. When the
trailer also has `_ff.pt` and `_ff.back`, the tag part is shorter by the length of their text. The first
datagram of a cycle starts with `sim.t:` (the model clock), which the benchmark client uses to find cycle boundaries.

## Sequence trailer

Every datagram ends, before the NUL, with three pseudo-tags (appended, so a stock reader sees ordinary points it has no use for;
bennu's `InputModule` ignores names it did not subscribe to):

| tag | meaning |
|---|---|
| `_ff.seq` | count of datagrams this endpoint has sent since the process started; +1 per datagram, across cycles |
| `_ff.cyc` | publish cycle number of this endpoint; equal in every datagram of one cycle, +1 per cycle |
| `_ff.t` | send time, unix ns |
| `_ff.pt` | plant time (the model clock) of the values, in seconds with three decimals. Only a provider that runs with `--rewind` sends it, as a fourth pseudo-tag after `_ff.t` |
| `_ff.back` | how many times this provider has gone back since it started. It always follows `_ff.pt` |

`_ff.pt` can go back: [`ferrofire rewind`](tools.md#rewind) puts the plant at an earlier time. If the plant publishes less than once
per second, the first `_ff.pt` after that can be the same as before, or later. A higher `_ff.back` is the sure sign. `_ff.seq`,
`_ff.cyc` and `_ff.t` go on rising then, so no receiver drops a datagram. While the plant is held for a rewind, or stopped by
[`ferrofire break`](tools.md#break-step-and-continue), the provider sends the same values again with the same `_ff.pt` and `_ff.back`.

Counters are per endpoint (per group), so each per-RTU stream has its own `seq`. A gap in `seq` is exactly the number of lost datagrams.

## Endpoints

`udp://[iface;]host:port`, `host` an IPv4 address (multicast or unicast). Default `udp://*;239.0.0.1:40000`; `iface` is the local address
that owns the outgoing interface (`IP_MULTICAST_IF`), `*` or absent lets the kernel pick. TTL 1, loopback on. One endpoint carries all
tags by default; `publish_slices:` in the model or `--publish-tags ENDPOINT=a,b,c|@config.xml` add endpoints that carry only the
named tags (a tag may be in several). `publish_full_rate:` / `run --full-rate` makes the all-tags endpoint carry 1/N of the tags per
cycle (N = full period / publish period), in snapshot order, so the whole set refreshes once per full period; a cycle may then be a
partial message, as a multi-datagram cycle already is. `gt`/`top` update a tag only when it is sent, so `--gt-stale-after` must exceed the full period. Two endpoints with the same group would share a stream, so duplicates are refused at startup.

## Refresh and loss model

Every cycle carries the **full state**, repeated at the publish period (default 100 ms). There is no retransmission, no ack and no
per-subscriber state, and a subscriber that starts late has everything after at most one period. This is the same model as OPC UA Part 14
(PubSub, UADP) and IEC 61850 GOOSE (periodic repeat of the full dataset): the receiver is stateless apart from "last value". The cost is
bandwidth, bounded and constant: tags x period.

Loss is **not** healed within one period. A cycle of D datagrams is complete only if all D arrive: with independent loss p that is
(1-p)^D (measured, [bench B and C](bench/datagram-v1-bench.md#b-and-c-datagram-loss-by-_ffseq-cycle-loss-and-staleness-under-tc-netem):
100 tags, D=3, 96.2 % at 1 % loss and 85.3 % at 5 %; 800 tags, D=18, 80.7 % and 36.9 %). A tag whose datagram was lost keeps its last
value until its next one arrives, so the staleness of one tag is a few periods, not one: p99 about 2-3 periods at 1 % loss and 3-9 periods
at 5 % (p50 stays at one period). Reading one tag is better than waiting for the whole state; per-RTU slices (`publish_slices`) shrink D
and help the same way. Receivers apply values per tag, newest cycle wins, and tolerate chunks of one cycle arriving out of order
(see the receiver rules below). A device should mark its inputs stale after 3 missed publish periods, not on the first lost datagram.

Multicast flooding: with IGMP snooping off, a switch delivers every group to every port (the live range's bystander NICs each received the
full stream, [bench section G3](bench/datagram-v1-bench.md#g3-ovs-multicast-snooping-off-and-on)). Enable it on the range switch (OVS:
`mcast_snooping_enable=true`) together with an IGMP querier, or an aging time longer than the run when there is none (joins are otherwise
not refreshed and the entries age out).

## Failure behaviour

Sender (provider):
- The send socket is non-blocking. The sender raises its send buffer to what one whole cycle needs (payload plus about 768 bytes of
  kernel overhead per datagram, requested size capped at 4 MiB). With `CAP_NET_ADMIN` (root in a VM; a container needs `--cap-add NET_ADMIN`) it uses `SO_SNDBUFFORCE`. Without it,
  `net.core.wmem_max` is the limit, and a common value (212992) holds about 180 full datagrams: for a larger cycle, set
  `sysctl -w net.core.wmem_max=4194304` on the provider host. When the buffer is still full, the sender waits for writability (`poll`)
  for at most 10 ms per publish cycle in total, so the engine tick is never blocked unboundedly. A 8112-tag cycle (about 160 datagrams) goes out with the default buffers.
- What cannot be sent in that budget, or is refused outright (ENOBUFS, network unreachable, interface down, ...), costs that datagram: it is
  counted (`Publisher::dropped`), logged at most once per 10 s, and the engine tick goes on. `seq` still advances, so receivers see the gap.
- Interface `*` (`udp://*;239.0.0.1:40000`) sets `IP_MULTICAST_IF` to the first non-loopback IPv4 address that is up, as libzmq's udp_engine
  does, so a flat VLAN host with only an interface address (no 224.0.0.0/4 route, no default route) sends instead of failing ENETUNREACH.
  The chosen address is logged once at start-up. An explicit interface address in the endpoint (`udp://10.1.1.2;...`) is authoritative.
  With no usable interface the kernel's own routing decides, as before.
- Datagram bytes are produced and sent from the engine thread right after each tick (`publish_all`): there is no queue to back up.

Receiver (`ferrofire::datagram::Receiver`; the rules for the bench client and the Rust field device). A datagram is ignored, never fatal, when it is:

| case | rule |
|---|---|
| shorter than its `group_len`, empty, or not UTF-8 | garbage, dropped |
| another group | not ours, dropped |
| body whose last point lacks its comma (pybennu's HELICS, OPAL-RT and Siren providers; the final NUL is optional too) | accepted, as stock does: UDP delivers a datagram whole and the receive buffer holds the largest, so it is not a cut |
| tag not subscribed | the point is skipped |
| point with no `:`, empty name or a value that is not a finite number / `true` / `false` | the point is skipped, the others of the datagram count |
| `_ff.seq` already seen (the last 256 are remembered) or 256 or more behind the newest | duplicate, dropped. A lower seq that is new is a chunk that overtook its neighbour: accepted |
| tag value from an older `_ff.cyc` than the newest applied for that tag | that value is dropped (all of them: the datagram is stale); newer or equal cycles apply, so values are per tag, newest cycle wins |
| `_ff.seq` not above the newest seen but `_ff.t` newer | the provider restarted (counter back at 0): everything remembered is forgotten, the datagram accepted |
| 20 datagrams in a row that are 256 or more behind the newest `_ff.seq`, each with a higher `_ff.seq` than the one before | they are the provider, and what is remembered is wrong (one forged datagram can do that): everything remembered is forgotten, the 20th is accepted |
| `_ff.seq` is current, but `_ff.cyc` is 256 or more behind the newest cycle | the newest cycle was wrong: all cycles are forgotten, the datagram accepted |
| no `_ff.*` tags (stock provider) | nothing to order by, accepted |

The receiver keeps its last values, so after any of these it simply shows the previous state until the next good cycle.
Last-value hold is made visible: `Receiver::quality(tag)` returns `(Good | Stale, age)`, where age is how many publish periods (`_ff.cyc`, the newest seen in any datagram minus the cycle the tag was last applied in) the held value is behind. A tag is `Stale` at `stale_after` missed periods (default 3, `set_stale_after`). The value is still held, never dropped; it maps to OPC UA `Uncertain_LastUsableValue` / a DNP3 quality flag later. Age counts cycles, so total silence (no datagram at all) does not advance it: the caller watches for that.

What stock bennu does (`Client.cpp`, `Subscriber.cpp`): the **request** client uses a 5 s timeout and 3 tries (lazy pirate: close and
recreate the socket after the last), so while the provider is down an RTU's writes stall up to ~15 s; reads from the multicast stream
simply go stale. Unknown point names in an update are ignored. A malformed `ERR=` is logged, not fatal. The Rust field device should
not copy the 5 s: use a 1 s reply timeout, 2 tries, then recreate the socket (linger 0), with 100 ms to 1 s backoff, and mark the
RTU's inputs stale after 3 missed publish periods. See section 14 of the [field-device spec](https://github.com/adamsrnmsu/ferrofire/blob/main/docs/field-device-spec.md).

Measured on the live range ([section G of the benchmark report](bench/datagram-v1-bench.md#g-live-range-waterway-arm64-across-ovs)): the stock device ran 1 h on the sequenced
stream with no restart and no log line about the `_ff.*` tags, and kept running through 11,000 injected malformed datagrams, but it has no validation of its own: every `name:value,` point it can parse is applied, including the complete
points of a datagram cut at a point boundary and `nan`/`inf` values. A stock receiver therefore shows transient wrong values (until the next good cycle, 100 ms) while garbage arrives; it does not crash. The datagram has no
authentication, so anyone on the segment can set values the same way. The `Receiver` rules in the table above are what a Rust field device should do instead. The stock Modbus/TCP server leaks one fd per closed
client connection: a poller must keep its connection open.

Provider request side (REP): every request gets exactly one reply on every path (unknown tag, malformed text, bad value, empty,
oversized over 64 KiB, non-UTF-8, several frames, a panic inside a handler: `ERR=<reason naming the tag or problem>`), the receive
loop wakes at least every 100 ms, and the shared state's locks ignore poisoning, so one bad request cannot wedge a client or the engine.

## Tooling

- `tools/wireshark/ferrofire_datagram.lua`: Wireshark dissector (group, every point, `_ff.seq/cyc/t/pt/back`, truncation warnings). It claims
  UDP port 40000; use Decode As for another port. `tools/wireshark/test.sh` checks it with tshark against the test vectors above.
- `ferrofire::datagram::Receiver`: reference receiver implementing the table above.
