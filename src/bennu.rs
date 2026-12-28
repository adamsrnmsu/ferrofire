//! Native bennu provider frontend (spec 2.1): ZMQ REP (QUERY/READ/WRITE) + UDP RADIO/DISH datagrams.
//! Wire formats are matched from the bennu protocol documentation only; no bennu code is used.
//! Pure pieces (hash, framing, chunking, request handling) are plain functions so tests need no sockets.

use crate::hint::{did_you_mean, lock, show, RateLimit};
use crate::model::SliceSpec;
use crate::model::{Model, Value, WriteSpec};
use crate::rewind::{PlantTime, Turn};
use crate::transport::{self, Publisher};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::net::{Ipv4Addr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

// ---- group hash ----------------------------------------------------------------------------------------------

/// libstdc++ `std::hash<std::string>` (64-bit `_Hash_bytes`, seed 0xc70f6907), reimplemented from the published algorithm.
pub fn libstdcxx_hash(data: &[u8]) -> u64 {
    const MUL: u64 = 0xc6a4_a793_5bd1_e995;
    let shift_mix = |v: u64| v ^ (v >> 47);
    let len = data.len();
    let mut hash = 0xc70f_6907u64 ^ (len as u64).wrapping_mul(MUL);
    let (chunks, rest) = data.as_chunks::<8>();
    for c in chunks {
        let d = shift_mix(u64::from_le_bytes(*c).wrapping_mul(MUL)).wrapping_mul(MUL);
        hash = (hash ^ d).wrapping_mul(MUL);
    }
    if !rest.is_empty() {
        let d = rest.iter().rev().fold(0u64, |a, &b| (a << 8) | b as u64);
        hash = (hash ^ d).wrapping_mul(MUL);
    }
    shift_mix(shift_mix(hash).wrapping_mul(MUL))
}

/// Strip an `iface;` part: `udp://10.1.1.2;239.0.0.1:40000` -> `udp://239.0.0.1:40000`.
pub fn strip_iface(ep: &str) -> String {
    match (ep.find(';'), ep.find("//")) {
        (Some(semi), Some(sl)) if sl + 2 <= semi => format!("{}{}", &ep[..sl + 2], &ep[semi + 1..]),
        _ => ep.to_string(),
    }
}

/// RADIO/DISH group: lowercase hex of the hash (no zero padding) minus its last digit (max group length is 15).
pub fn group_for(endpoint: &str) -> String {
    let h = format!("{:x}", libstdcxx_hash(strip_iface(endpoint).as_bytes()));
    h[..h.len() - 1].to_string()
}

// ---- framing -------------------------------------------------------------------------------------------------

/// UDP datagram as libzmq's RADIO writes it: `[u8 group_len][group][body]`.
pub fn frame(group: &str, body: &[u8]) -> Vec<u8> {
    let mut d = Vec::with_capacity(1 + group.len() + body.len());
    d.push(group.len() as u8);
    d.extend_from_slice(group.as_bytes());
    d.extend_from_slice(body);
    d
}

/// Inverse of `frame` (what a DISH does); None for a malformed datagram.
pub fn unframe(d: &[u8]) -> Option<(&str, &[u8])> {
    let n = *d.first()? as usize;
    if n > d.len() - 1 {
        return None;
    }
    Some((std::str::from_utf8(&d[1..1 + n]).ok()?, &d[1 + n..]))
}

/// Split `a:1,b:2,` into chunks of whole `part,` pieces: empty parts skipped, an over-long single part returned alone.
pub fn chunk_message(msg: &str, mtu: usize) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    for p in msg.split(',').filter(|p| !p.is_empty()) {
        if !cur.is_empty() && cur.len() + p.len() + 1 >= mtu {
            out.push(std::mem::take(&mut cur));
        }
        cur.push_str(p);
        cur.push(',');
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Chunk size: UDP + IP + group headers still fit a 1500-byte Ethernet MTU.
pub const CHUNK: usize = 1400;

/// Bytes kept free in every chunk for the sequence trailer: `_ff.seq:` + `_ff.cyc:` + `_ff.t:` with 20-digit values is 85.
pub const TRAILER_MAX: usize = 96;

pub fn fmt_value(v: Value) -> String {
    match v {
        Value::Binary(b) => b.to_string(),
        Value::Analog(x) => {
            let mut s = String::new();
            push_f64(&mut s, x);
            s
        }
    }
}

/// `x` as `f64` Display writes it: shortest round trip, never an exponent. `ryu` is much faster than Display, but it
/// writes `1.0` for `1` and `1e21` for large or tiny values, so only its plain forms are used. The rest goes to Display.
/// It also breaks a tie between two shortest texts to the even digit, where Display rounds up (`730048651755878.25`).
/// A tie needs a value with a short exact decimal, so those values go to Display too (see `short_exact_decimal`).
fn push_f64(s: &mut String, x: f64) {
    if x.is_finite() && !short_exact_decimal(x) {
        let mut b = ryu::Buffer::new();
        let r = b.format_finite(x);
        if !r.contains('e') {
            s.push_str(r.strip_suffix(".0").unwrap_or(r));
            return;
        }
    }
    use std::fmt::Write;
    let _ = write!(s, "{x}");
}

/// True when `x` is a fraction `m / 2^j` (m odd, j above 0) whose exact decimal is short. `m * 5^j` is that digit string,
/// and a tie needs 18 digits or fewer, so `bits(m) + 2.32 j` below 61. The test `bits(m) + 2 j <= 64` is a little wider,
/// which is safe: a value that passes goes to Display. Whole numbers and values with long expansions (most measured
/// values) are false. Zero and subnormals have a huge `j`, so they are false too (they print with an exponent anyway).
pub fn short_exact_decimal(x: f64) -> bool {
    let b = x.to_bits();
    // The implicit bit is wrong for a subnormal (exponent 0), but harmless: its `j` is far too large to pass.
    let m = (b & ((1 << 52) - 1)) | (1 << 52);
    let tz = m.trailing_zeros() as i32;
    let j = 1075 - ((b >> 52) & 0x7ff) as i32 - tz;
    j > 0 && 53 - tz + 2 * j <= 64
}

/// One publish tick as a `tag:value,...` message.
pub fn snapshot_msg(snap: &[(String, Value)]) -> String {
    let mut s = String::new();
    msg_of(&mut s, snap.iter().map(|(t, v)| (t.as_str(), *v)));
    s
}

/// `tag:value,` for each point, written straight into `s` (emptied first, so its capacity is reused).
fn msg_of<'a>(s: &mut String, points: impl Iterator<Item = (&'a str, Value)>) {
    s.clear();
    for (t, v) in points {
        s.push_str(t);
        s.push(':');
        match v {
            Value::Binary(b) => s.push_str(if b { "true" } else { "false" }),
            Value::Analog(x) => push_f64(s, x),
        }
        s.push(',');
    }
}

/// The pseudo-tags appended to every datagram (ferrofire datagram v1): the per-endpoint datagram counter, the
/// publish-cycle counter and the send time in unix ns. Stock bennu ignores point names it does not subscribe to.
pub fn trailer(seq: u64, cyc: u64, t_ns: u64) -> String {
    format!("_ff.seq:{seq},_ff.cyc:{cyc},_ff.t:{t_ns},")
}

/// The wire chunks of a `tag:value,...` message: whole points, then the trailer (and `_ff.pt` and `_ff.back`, when there is a
/// plant time), then a NUL. Datagram `i` of the cycle carries `seq0 + i`. The tag part is cut short of `CHUNK` by what the
/// trailer can take, so no chunk exceeds `CHUNK`.
pub fn chunks_nul(
    msg: &str,
    seq0: u64,
    cyc: u64,
    t_ns: u64,
    plant: Option<PlantTime>,
) -> Vec<Vec<u8>> {
    let plant = plant.map_or(String::new(), |(t, back)| {
        format!("_ff.pt:{t:.3},_ff.back:{back},")
    });
    chunk_message(msg, CHUNK - TRAILER_MAX - plant.len())
        .into_iter()
        .zip(seq0..)
        .map(|(c, seq)| {
            let mut b = (c + &trailer(seq, cyc, t_ns) + &plant).into_bytes();
            b.push(0);
            b
        })
        .collect()
}

/// Framed datagrams for one publish cycle of an already-built message.
pub fn datagrams_msg(group: &str, msg: &str, seq0: u64, cyc: u64, t_ns: u64) -> Vec<Vec<u8>> {
    datagrams_at(group, msg, (seq0, cyc, t_ns), None)
}

/// `datagrams_msg` for the trailer values `(seq0, cyc, t_ns)` and the plant time.
pub fn datagrams_at(
    group: &str,
    msg: &str,
    (seq0, cyc, t_ns): (u64, u64, u64),
    plant: Option<PlantTime>,
) -> Vec<Vec<u8>> {
    chunks_nul(msg, seq0, cyc, t_ns, plant)
        .into_iter()
        .map(|b| frame(group, &b))
        .collect()
}

// ---- request handling ----------------------------------------------------------------------------------------

#[derive(Default)]
pub struct Shared {
    pub snap: Vec<(String, Value)>,
    pub queue: Vec<(String, Value)>,
}

pub struct Meta {
    pub tags: Vec<String>,
    /// The QUERY reply body, built with the `Meta` from `tags` (the tag list is fixed once a model is loaded).
    query: String,
    pub writable: HashSet<String>,
    /// Type and limits of each writable tag.
    pub specs: HashMap<String, WriteSpec>,
    /// Why a write to a tag is refused (wire-driven tags of a version 2 model).
    refused: HashMap<String, String>,
    /// Limits the runtime "bad request" warnings to one per `WARN_EVERY`.
    pub warn: RateLimit,
}

/// Largest request the provider looks at; a bigger one is answered `ERR`, not parsed.
pub const MAX_REQUEST: usize = 64 * 1024;
const WARN_EVERY: Duration = Duration::from_secs(10);

impl Meta {
    /// The same `Meta` with the provider health tags listed after the model's (READ only: they are no model input).
    pub fn with_health(mut self) -> Meta {
        self.tags.extend(crate::health::TAGS.map(String::from));
        self.query = format!(
            "ACK={}",
            self.tags
                .iter()
                .map(|t| format!("{t},"))
                .collect::<String>()
        );
        self
    }

    pub fn of(m: &Model) -> Meta {
        let tags: Vec<String> = m.tags().map(|(t, _)| t.to_string()).collect();
        // A mode-selector input (a device `<id>.fault`) is writable even when no output republishes it. It stays out of
        // `tags`, so the QUERY reply and the snapshot of every model are unchanged.
        let modal = m.input_tags().filter(|t| m.input_modes(t).is_some());
        let can: Vec<String> = (tags.iter().map(String::as_str).chain(modal))
            .filter(|t| m.writable(t))
            .map(String::from)
            .collect();
        let writable = can.iter().cloned().collect();
        let specs = can
            .iter()
            .filter_map(|t| Some((t.clone(), m.write_spec(t)?)))
            .collect();
        let refused = (tags.iter())
            .filter_map(|t| Some((t.clone(), m.write_refusal(t)?)))
            .collect();
        let query = format!(
            "ACK={}",
            tags.iter().map(|t| format!("{t},")).collect::<String>()
        );
        Meta {
            tags,
            query,
            writable,
            specs,
            refused,
            warn: RateLimit::new(WARN_EVERY),
        }
    }
}

pub fn parse_value(s: &str) -> Option<Value> {
    match s {
        "true" => Some(Value::Binary(true)),
        "false" => Some(Value::Binary(false)),
        _ => s
            .parse()
            .ok()
            .filter(|v: &f64| v.is_finite())
            .map(Value::Analog),
    }
}

/// One request -> one reply, always (a REP socket must answer or it wedges). Both carry a trailing NUL.
pub fn handle(req: &[u8], meta: &Meta, sh: &Mutex<Shared>) -> Vec<u8> {
    if req.len() > MAX_REQUEST {
        let n = req.len();
        return with_nul(format!(
            "ERR=request too large ({n} bytes, limit {MAX_REQUEST})"
        ));
    }
    with_nul(reply(req, meta, sh))
}

/// Every reply on the wire, in both providers, ends with a NUL.
pub fn with_nul(reply: String) -> Vec<u8> {
    let mut r = reply.into_bytes();
    r.push(0);
    r
}

/// `READ=tag` -> `ACK=value`; `READ=a,b,...` -> `ACK=a:va,b:vb,` (the update format, request order), the first unknown tag is an ERR.
/// ponytail: one linear scan of the snapshot per requested tag; index it if batches of thousands are ever asked for.
fn read(payload: &str, sh: &Mutex<Shared>) -> String {
    let sh = lock(sh);
    let find = |t: &str| sh.snap.iter().find(|(n, _)| n == t).map(|(_, v)| *v);
    let missing = |t: &str| {
        let hint = did_you_mean(t, sh.snap.iter().map(|(n, _)| n.as_str()));
        format!("ERR=Tag '{}' not found{hint}", show(t))
    };
    if !payload.contains(',') {
        return match find(payload) {
            Some(v) => format!("ACK={}", fmt_value(v)),
            None => missing(payload),
        };
    }
    let mut out = String::from("ACK=");
    for t in payload.split(',').filter(|t| !t.is_empty()) {
        match find(t) {
            Some(v) => out.push_str(&format!("{t}:{},", fmt_value(v))),
            None => return missing(t),
        }
    }
    out
}

fn reply(req: &[u8], meta: &Meta, sh: &Mutex<Shared>) -> String {
    let Ok(req) = std::str::from_utf8(req) else {
        return "ERR=request is not UTF-8".into();
    };
    let req = req.trim_end_matches('\0');
    let Some((op, payload)) = req.split_once('=') else {
        return format!("ERR=Malformed request '{}'", show(req));
    };
    match op.to_ascii_lowercase().as_str() {
        "query" => meta.query.clone(),
        "read" => read(payload, sh),
        "write" => match check_write_text(meta, payload) {
            // all-or-nothing: the field device's retry logic isolates a bad point
            Ok(batch) => {
                lock(sh).queue.extend(batch);
                "ACK=".into()
            }
            Err(e) => {
                if e.refused && meta.warn.allow(Instant::now()) {
                    tracing::warn!("rejected WRITE: {}", e.msg);
                }
                format!("ERR={}", e.msg)
            }
        },
        _ => format!("ERR=Unknown command type '{}'", show(op)),
    }
}

/// Why a write text was refused. `refused`: a tag that is unknown or read-only (the REP also logs those, rate limited).
pub struct WriteError {
    pub msg: String,
    pub refused: bool,
}

/// `point:value,point:value` (the body of a REP `WRITE=` and of a HELICS command message) judged as a unit: every point
/// must be writable, parse and pass its `WriteSpec`, or nothing is applied.
pub fn check_write_text(meta: &Meta, text: &str) -> Result<Vec<(String, Value)>, WriteError> {
    let mut batch = vec![];
    for point in text.split(',').filter(|p| !p.is_empty()) {
        let Some((tag, val)) = point.split_once(':') else {
            return Err(unfit(format!("Malformed point '{}'", show(point))));
        };
        batch.push(check_point(meta, tag, parse_value(val), val)?);
    }
    Ok(batch)
}

/// `[{"tag":"point","value":1.5},...]` (a HELICS command message as OT-sim's I/O module and a `<command>` with
/// `<format>json` write it) judged as `check_write_text` judges its text. A value is a boolean or a finite number.
pub fn check_write_json(meta: &Meta, text: &str) -> Result<Vec<(String, Value)>, WriteError> {
    let items: Vec<serde_json::Value> = serde_json::from_str(text)
        .map_err(|_| unfit("Malformed JSON: not a list of {tag, value}".into()))?;
    items.iter().map(|item| check_item(meta, item)).collect()
}

/// One `{"tag":..., "value":...}` of a JSON write. Other keys are ignored; no `value` is a bad value.
fn check_item(meta: &Meta, item: &serde_json::Value) -> Result<(String, Value), WriteError> {
    let Some(tag) = item.get("tag").and_then(|t| t.as_str()) else {
        return Err(unfit(format!(
            "Malformed item '{}'",
            show(&item.to_string())
        )));
    };
    let value = item.get("value").unwrap_or(&serde_json::Value::Null);
    check_point(meta, tag, json_value(value), &value.to_string())
}

/// A JSON value as a point's: `true`/`false` binary, a finite number analog, anything else none.
fn json_value(v: &serde_json::Value) -> Option<Value> {
    match v {
        serde_json::Value::Bool(b) => Some(Value::Binary(*b)),
        _ => v.as_f64().filter(|x| x.is_finite()).map(Value::Analog),
    }
}

/// One point of a write: `tag` must be writable, `v` a value (`shown` is what the sender wrote for it) that passes the
/// tag's `WriteSpec`.
fn check_point(
    meta: &Meta,
    tag: &str,
    v: Option<Value>,
    shown: &str,
) -> Result<(String, Value), WriteError> {
    if !meta.writable.contains(tag) {
        return Err(WriteError {
            msg: refusal(meta, tag),
            refused: true,
        });
    }
    let v = v.ok_or_else(|| unfit(format!("Bad value '{}' for '{tag}'", show(shown))))?;
    match meta.specs.get(tag).map(|s| s.check(tag, v)) {
        Some(Err(msg)) => Err(unfit(msg)),
        _ => Ok((tag.to_string(), v)),
    }
}

/// A write refused for its form or its value, not for its tag.
fn unfit(msg: String) -> WriteError {
    WriteError {
        msg,
        refused: false,
    }
}

/// The message for a write to a tag that is unknown or read-only, with a suggestion.
fn refusal(meta: &Meta, tag: &str) -> String {
    let hint = did_you_mean(tag, meta.writable.iter().map(String::as_str));
    match meta.refused.get(tag) {
        Some(why) => format!("Tag '{}' is read-only: {why}", show(tag)),
        None => format!("Tag '{}' is unknown or read-only{hint}", show(tag)),
    }
}

// ---- sockets and threads -------------------------------------------------------------------------------------

pub static STOP: AtomicBool = AtomicBool::new(false);
pub extern "C" fn on_signal(_: libc::c_int) {
    STOP.store(true, Ordering::SeqCst);
}

/// Start logging; SIGINT and SIGTERM raise `STOP`, which every loop in the process polls.
pub fn install_signals() {
    crate::trace::init(); // every long-running subcommand starts here, so logging starts with it
    crate::sys::on_stop_signals(on_signal);
}

/// Sleep in short slices until `deadline`, returning early on `STOP` so a stop signal is noticed promptly.
pub fn sleep_until(deadline: Instant, slice: Duration) {
    while !STOP.load(Ordering::SeqCst) && Instant::now() < deadline {
        std::thread::sleep(slice);
    }
}

/// `udp://[iface;]host:port` -> (iface, destination)
pub fn parse_udp(ep: &str) -> Result<(Option<String>, SocketAddr), String> {
    let rest = ep
        .strip_prefix("udp://")
        .ok_or_else(|| format!("publish endpoint `{ep}` must be udp://[iface;]group:port"))?;
    let (iface, dest) = match rest.rsplit_once(';') {
        Some((i, d)) => (Some(i.to_string()).filter(|i| i != "*"), d),
        None => (None, rest),
    };
    let addr = dest
        .to_socket_addrs()
        .map_err(|e| format!("{dest}: {e}"))?
        .find(SocketAddr::is_ipv4)
        .ok_or_else(|| format!("{dest}: no IPv4 address"))?;
    Ok((iface, addr))
}

fn multicast_setup(s: &UdpSocket, iface: Option<&str>) -> Result<(), String> {
    s.set_multicast_ttl_v4(1).map_err(|e| e.to_string())?; // libzmq multicast_hops default
    s.set_multicast_loop_v4(true).map_err(|e| e.to_string())?; // same-host subscribers work
    let a: Ipv4Addr = match iface {
        Some(i) => i
            .parse()
            .map_err(|_| format!("interface `{i}`: only IPv4 addresses are supported"))?,
        // `*`: like libzmq, send out of the first non-loopback IPv4 interface that is up, so a flat VLAN with no 224/4
        // or default route still works. Nothing found: the kernel's own pick, as before.
        None => match crate::sys::first_up_ipv4() {
            Some(a) => {
                tracing::info!(
                    "multicast interface `*` -> {a} (first non-loopback IPv4 that is up)"
                );
                a
            }
            None => {
                tracing::warn!("multicast interface `*`: no non-loopback IPv4 interface is up; the kernel picks");
                return Ok(());
            }
        },
    };
    crate::sys::set_multicast_if(s, a)
}

pub fn udp_sender(iface: Option<&str>, dest: SocketAddr) -> Result<UdpSocket, String> {
    let s = UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
    if dest.ip().is_multicast() {
        multicast_setup(&s, iface)?;
    }
    Ok(s)
}

/// Largest SO_SNDBUF we ask for (the kernel doubles it; without CAP_NET_ADMIN net.core.wmem_max is the limit).
pub const SNDBUF_CAP: usize = 4 << 20;
/// Kernel cost of one queued datagram beyond its payload (sk_buff, headers), generous; the kernel's doubling covers the rest.
const SKB_OVERHEAD: usize = 768;

/// Make the send buffer hold a whole cycle of `need` bytes (capped at SNDBUF_CAP); returns the size now in effect.
/// A buffer already big enough is left alone. A bigger cycle than the cap/wmem_max allows falls back on `send_all`'s wait.
pub fn grow_sndbuf(s: &UdpSocket, need: usize) -> usize {
    let r = socket2::SockRef::from(s);
    let have = r.send_buffer_size().unwrap_or(0);
    if have >= need {
        return have;
    }
    let ask = need.min(SNDBUF_CAP);
    // best effort: a refused setsockopt leaves the old size and `send_all` handles the rest
    if crate::sys::force_send_buffer(s, ask).is_err() {
        let _ = r.set_send_buffer_size(ask);
    }
    r.send_buffer_size().unwrap_or(have)
}

/// Bytes the kernel needs to queue every datagram of one cycle.
pub fn cycle_bytes(ds: &[Vec<u8>]) -> usize {
    ds.iter().map(|d| d.len() + SKB_OVERHEAD).sum()
}

/// Send every datagram in order. A full send buffer (EAGAIN) waits for writability, at most `budget` for the whole call,
/// so the engine tick never blocks unboundedly. Anything still unsent (budget out, or a hard error such as ENETUNREACH)
/// is dropped and counted: returns the number dropped and the last error. Each datagram keeps its seq, so receivers see the gap.
pub fn send_all(
    ds: &[Vec<u8>],
    mut send: impl FnMut(&[u8]) -> std::io::Result<usize>,
    mut wait: impl FnMut(Duration) -> bool,
    budget: Duration,
) -> (u64, Option<std::io::Error>) {
    let (t0, mut dropped, mut last) = (Instant::now(), 0, None);
    for d in ds {
        loop {
            match send(d) {
                Ok(_) => break,
                Err(e) => {
                    let blocked = e.kind() == std::io::ErrorKind::WouldBlock;
                    let left = budget.saturating_sub(t0.elapsed());
                    if blocked && !left.is_zero() && wait(left) {
                        continue;
                    }
                    dropped += 1;
                    last = Some(e);
                    break;
                }
            }
        }
    }
    (dropped, last)
}

const USAGE: &str = "ferrofire run [model.yaml | --model model.yaml] [--server tcp://0.0.0.0:5555] [--publish 'udp://*;239.0.0.1:40000'] [--publish-tags 'ENDPOINT=a,b,c' | 'ENDPOINT=@config.xml']... [--rate 0.1] [--full-rate 2] [--gt-addr HOST:PORT [--gt-stale-after 2]] [--stamp-writes] [--no-hardware] [--rewind]";

pub fn main(args: RunArgs) {
    exit_on_err("run", USAGE, run(args));
    crate::helics::finish();
}

/// A subcommand's failure: `ferrofire <cmd>: <error>` and its usage on stderr, exit 1.
pub fn exit_on_err(cmd: &str, usage: &str, res: Result<(), String>) {
    if let Err(e) = res {
        eprintln!("ferrofire {cmd}: {e}\nusage: {usage}");
        std::process::exit(1);
    }
}

/// Serve a model over the field-device REP protocol and publish its tags.
#[derive(Debug, clap::Parser)]
#[command(name = "ferrofire run")]
pub struct RunArgs {
    /// Model file (or give it with --model)
    #[arg(value_name = "MODEL.YAML", conflicts_with = "model")]
    pos_model: Option<String>,
    /// Model file
    #[arg(long, value_name = "MODEL.YAML")]
    model: Option<String>,
    /// REP endpoint
    #[arg(long, default_value = "tcp://0.0.0.0:5555")]
    pub server: String,
    /// All-tags publish endpoint, e.g. 'udp://*;239.0.0.1:40000' (default endpoint when no slices are given)
    #[arg(long, value_name = "ENDPOINT")]
    pub publish: Option<String>,
    /// Publish period in seconds (default: the model's publish_rate, else 0.1)
    #[arg(long, value_name = "SECONDS")]
    pub rate: Option<f64>,
    /// Period of the all-tags endpoint's full set in seconds, spread over the publishes in between (default: the model's publish_full_rate, else every publish)
    #[arg(long, value_name = "SECONDS")]
    pub full_rate: Option<f64>,
    /// Per-RTU slice 'ENDPOINT=a,b,c' or 'ENDPOINT=@config.xml', repeatable
    #[arg(long = "publish-tags", value_name = "SPEC")]
    pub slices: Vec<String>,
    /// config.ini whose [elastic] section turns on the Elasticsearch/OpenSearch export (docs/ground-truth-elastic.md)
    #[cfg(feature = "elastic")]
    #[arg(long, value_name = "CONFIG.INI")]
    pub config: Option<String>,
    /// Serve the read-only ground-truth page (tag table with value, age, staleness; /tags.json) on HOST:PORT; off unless given
    #[arg(long, value_name = "HOST:PORT")]
    pub gt_addr: Option<String>,
    /// Seconds without a publish after which the ground-truth page shows a tag as stale
    #[arg(long, value_name = "SECONDS", default_value_t = crate::gt::STALE_AFTER, value_parser = crate::gt::positive)]
    pub gt_stale_after: f64,
    /// Print an `Applied:` line per accepted write: when it was applied and when the step that re-solved it finished (unix ns)
    #[arg(long)]
    pub stamp_writes: bool,
    /// Do not open any `hardware:` device of the model: its inputs read their `initial` and nothing is written
    #[arg(long)]
    pub no_hardware: bool,
    /// Leave out the `ferrofire.*` provider health tags (overruns, lag, worst tick, converged); the tag set is then the model's alone
    #[arg(long)]
    pub no_health_tags: bool,
    /// Keep a checkpoint per plant second for the last 10 minutes, for `ferrofire rewind`, and send the plant time in every datagram. Plain models only: no power, water network, transport lines, hardware or HELICS
    #[arg(long)]
    pub rewind: bool,
    #[command(flatten)]
    pub helics: crate::helics::Cli,
}

impl RunArgs {
    /// `--model` or the positional model, whichever was given.
    pub fn path(&self) -> Option<&str> {
        self.model.as_deref().or(self.pos_model.as_deref())
    }
}

// ---- publish targets: one endpoint per RTU, each with its own slice of the tags ------------------------------

/// An endpoint and the tags it carries (empty: all of them).
#[derive(Debug, PartialEq, Clone)]
pub struct Slice {
    pub endpoint: String,
    pub tags: Vec<String>,
}

/// A slice as the model YAML or the command line wrote it: tags inline or read from a bennu `config.xml`
/// (relative paths resolve against the model's directory).
pub fn resolve_slice(spec: &SliceSpec, base: Option<&std::path::Path>) -> Result<Slice, String> {
    let mut tags = spec.tags.clone();
    if let Some(f) = &spec.tags_from {
        let path = base.map_or(f.into(), |b| b.join(f));
        tags.extend(crate::pull::tags_from_file(&path.to_string_lossy())?);
    }
    Ok(Slice {
        endpoint: spec.endpoint.clone(),
        tags,
    })
}

/// The slice of the model file that goes to `endpoint`; `None`: a subscriber there hears the all-tags endpoint.
pub fn slice_at<'a>(model: &'a Model, endpoint: &str) -> Option<&'a SliceSpec> {
    let group = group_for(endpoint);
    (model.publish_slices.iter()).find(|s| group_for(&s.endpoint) == group)
}

/// `ENDPOINT=a,b,c` or `ENDPOINT=@config.xml`.
pub fn parse_slice(arg: &str) -> Result<SliceSpec, String> {
    let (endpoint, rest) = arg.split_once('=').ok_or_else(|| {
        format!("--publish-tags `{arg}`: expected ENDPOINT=a,b,c or ENDPOINT=@config.xml")
    })?;
    let (tags, tags_from) = match rest.strip_prefix('@') {
        Some(f) => (vec![], Some(f.to_string())),
        None => (rest.split(',').map(String::from).collect(), None),
    };
    Ok(SliceSpec {
        endpoint: endpoint.into(),
        tags,
        tags_from,
    })
}

/// Endpoints to publish to, each with its tags (None: all). `--publish` is the all-tags endpoint; slices add
/// per-RTU endpoints; with neither, the default endpoint carries everything. Tags must exist, endpoints must differ
/// (two with one group would share a counter stream), and a tag may appear in several slices.
pub fn plan(publish: Option<&str>, slices: Vec<Slice>, known: &[String]) -> Result<Plan, String> {
    let mut out: Plan = vec![];
    if publish.is_some() || slices.is_empty() {
        out.push((publish.unwrap_or(transport::DEFAULT_PUBLISH).into(), None));
    }
    let known: HashSet<&String> = known.iter().collect();
    for s in slices {
        let bad: Vec<String> = s
            .tags
            .iter()
            .filter(|t| !known.contains(t))
            .map(|t| format!("{t}{}", did_you_mean(t, known.iter().map(|k| k.as_str()))))
            .collect();
        if !bad.is_empty() || s.tags.is_empty() {
            return Err(format!(
                "publish slice {}: {}",
                s.endpoint,
                if s.tags.is_empty() {
                    "no tags".into()
                } else {
                    format!("unknown tags: {}", bad.join(", "))
                }
            ));
        }
        out.push((s.endpoint, Some(s.tags)));
    }
    let mut groups = HashSet::new();
    for (ep, _) in &out {
        if !groups.insert(group_for(ep)) {
            return Err(format!(
                "publish endpoint {ep} is listed twice (same RADIO group)"
            ));
        }
    }
    Ok(out)
}

/// Endpoint and tags (None: all) per publish target.
pub type Plan = Vec<(String, Option<Vec<String>>)>;

/// A publisher and the tags it carries.
pub struct Target {
    out: Box<dyn Publisher>,
    part: Option<Part>,
    /// The all-tags set goes out in this many chunks, one per publish (1: every publish carries all of it).
    spread: u64,
    /// The message text of the last publish; its capacity is reused.
    msg: RefCell<String>,
}

/// A slice: its tags, and where they sit in the snapshot the target was built for (`len` points, fixed for the life
/// of a model).
struct Part {
    tags: HashSet<String>,
    at: Vec<usize>,
    len: usize,
}

impl Target {
    /// Carries every tag.
    pub fn all(out: Box<dyn Publisher>) -> Target {
        Target::all_spread(out, 1)
    }

    /// Carries every tag, `n` publishes to the round: publish `j` sends the chunk `j % n` of `n` (`n == 1`: `all`).
    pub fn all_spread(out: Box<dyn Publisher>, n: u64) -> Target {
        Target {
            out,
            part: None,
            spread: n.max(1),
            msg: RefCell::default(),
        }
    }

    /// Carries `tags`; `order` is the snapshot's tag order (`Meta::tags`).
    pub fn slice(out: Box<dyn Publisher>, tags: HashSet<String>, order: &[String]) -> Target {
        let at = (0..order.len())
            .filter(|&i| tags.contains(&order[i]))
            .collect();
        let part = Part {
            tags,
            at,
            len: order.len(),
        };
        Target {
            out,
            part: Some(part),
            spread: 1,
            msg: RefCell::default(),
        }
    }
}

/// The points of a snapshot of `len` that publish `j` sends when the whole set goes out in `n` publishes.
pub fn chunk(len: usize, n: u64, j: u64) -> std::ops::Range<usize> {
    let (c, n) = ((j % n) as usize, n as usize);
    c * len / n..(c + 1) * len / n
}

/// The indices of `Target::points`; only a snapshot of another length than a slice was built for needs the box.
enum Points<'a> {
    Range(std::ops::Range<usize>),
    At(std::iter::Copied<std::slice::Iter<'a, usize>>),
    ByName(Box<dyn Iterator<Item = usize> + 'a>),
}

impl Iterator for Points<'_> {
    type Item = usize;
    fn next(&mut self) -> Option<usize> {
        match self {
            Points::Range(r) => r.next(),
            Points::At(i) => i.next(),
            Points::ByName(i) => i.next(),
        }
    }
}

impl Target {
    /// The message publish `j` sends this target (None when a spread target has nothing to send that round).
    pub fn message(&self, snap: &[(String, Value)], j: u64) -> Option<String> {
        let mut msg = String::new();
        msg_of(
            &mut msg,
            self.points(snap, j)
                .map(|i| (snap[i].0.as_str(), snap[i].1)),
        );
        (self.spread == 1 || !msg.is_empty()).then_some(msg)
    }

    /// The indices into `snap` that publish `j` sends to this target, in snapshot order. A snapshot of another
    /// length than the slice was built for is filtered by name instead of by position.
    fn points<'a>(&'a self, snap: &'a [(String, Value)], j: u64) -> Points<'a> {
        match &self.part {
            None => Points::Range(chunk(snap.len(), self.spread, j)),
            Some(p) if p.len == snap.len() => Points::At(p.at.iter().copied()),
            Some(p) => Points::ByName(Box::new(
                (0..snap.len()).filter(|&i| p.tags.contains(&snap[i].0)),
            )),
        }
    }
}

/// Send each target its part of `snap` (publish number `j`, counted from 0), in snapshot order. A spread target
/// sends its chunk `j % n` of `n` and nothing when that chunk is empty. `sent` is cleared, then gets the indices of
/// the points sent (a point in several targets is listed once per target; `top::publish` does not mind).
pub fn publish_all(targets: &[Target], snap: &[(String, Value)], j: u64, sent: &mut Vec<usize>) {
    sent.clear();
    for t in targets {
        let msg = &mut *t.msg.borrow_mut();
        let before = sent.len();
        let at = t.points(snap, j).inspect(|&i| sent.push(i));
        msg_of(msg, at.map(|i| (snap[i].0.as_str(), snap[i].1)));
        if t.spread > 1 && msg.is_empty() {
            sent.truncate(before);
            continue;
        }
        t.out.publish(msg);
    }
}

/// Rounds of the full set: `full / period` rounded, 1 when `full` is unset.
pub fn full_every(period: f64, full: Option<f64>) -> Result<u64, String> {
    let Some(full) = full else { return Ok(1) };
    if !full.is_finite() || full <= 0.0 {
        return Err("publish_full_rate must be greater than 0".into());
    }
    if full < period {
        return Err(format!(
            "publish_full_rate {full} is shorter than the publish period {period}"
        ));
    }
    Ok((full / period).round() as u64)
}

/// The full-set period: `--full-rate`, else the model's `publish_full_rate`.
pub fn full_period(rate: Option<f64>, model: &Model) -> Option<f64> {
    rate.or(model.publish_full_rate)
}

/// Published tags above which a snapshot's datagram text is worth a warning.
const TAG_WARN: usize = 10_000;

/// A warning when the model's snapshot has more than 10,000 tags: how many, and the MB/s of datagram text at its dt.
pub fn tag_warning(model: &Model) -> Option<String> {
    let snap = owned_snapshot(model);
    let dt = model.dt;
    (snap.len() > TAG_WARN).then(|| {
        format!(
            "Warn: {} published tags, about {:.1} MB/s of datagram text at dt {dt}",
            snap.len(),
            snapshot_msg(&snap).len() as f64 / dt / 1e6
        )
    })
}

/// A warning when the bundled bench result `bench` came from another host than `here`.
pub fn bench_warning(
    bench: Option<&crate::bench::Report>,
    here: &crate::bench::Host,
) -> Option<String> {
    let h = &bench.filter(|r| r.host != *here)?.host;
    Some(format!(
        "Warn: bench result is from {} ({} cores, {}); this host is {} ({} cores, {}); run ferrofire bench here",
        h.cpu, h.cores, h.arch, here.cpu, here.cores, here.arch
    ))
}

pub fn load_model(path: Option<&str>) -> Result<Model, String> {
    let path = path.ok_or("no model given")?;
    let yaml = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    Model::load_in(&yaml, std::path::Path::new(path).parent())
        .map_err(|e| crate::templates::load_error(e, &yaml, path))
}

/// Publish period: `--rate`, else the model's `publish_rate`, else 0.1 s.
pub fn publish_period(rate: Option<f64>, model: &Model) -> Result<f64, String> {
    let period = rate.or(model.publish_rate).unwrap_or(0.1);
    if period <= 0.0 {
        return Err("publish rate must be > 0".into());
    }
    Ok(period)
}

fn owned_snapshot(model: &Model) -> Vec<(String, Value)> {
    let mut snap = vec![];
    refresh(&mut snap, &model.snapshot());
    snap
}

/// Make `snap` the model's snapshot. The tag names never change for a loaded model, so the usual case only
/// overwrites the values; a buffer of other names (the first tick, a stale one) is rebuilt.
fn refresh(snap: &mut Vec<(String, Value)>, now: &[(&str, Value)]) {
    if snap.len() == now.len() && snap.iter().zip(now).all(|((a, _), (b, _))| a == b) {
        for ((_, v), (_, nv)) in snap.iter_mut().zip(now) {
            *v = *nv;
        }
    } else {
        *snap = now.iter().map(|&(t, v)| (t.to_string(), v)).collect();
    }
}

/// `--stamp-writes`: log when each accepted write was applied and solved (ww-1df.23.3).
static STAMP: AtomicBool = AtomicBool::new(false);

/// Provider health (see `health`), served and published after the model's tags while `HEALTH_ON`.
static HEALTH_ON: AtomicBool = AtomicBool::new(false);
static HEALTH: Mutex<crate::health::Health> = Mutex::new(crate::health::Health::new());

/// One `Applied:` line per accepted write (`rejected` tags are left out): the wall clock (unix ns) after the engine applied the
/// batch and after the step that re-solved it, then the tag and value. A bench joins these to its own send times (one clock when
/// it shares the host).
pub fn stamp_lines(
    applied: u64,
    solved: u64,
    writes: &[(String, Value)],
    rejected: &[String],
) -> Vec<String> {
    writes
        .iter()
        .filter(|(t, _)| !rejected.contains(t))
        .map(|(t, v)| {
            format!(
                "Applied: t_apply_ns={applied} t_solved_ns={solved} tag={t} val={}",
                fmt_value(*v)
            )
        })
        .collect()
}

/// Fill the REP copy of the snapshot (then `health`, the tags after the model's) and copy it to `out`. Both get the
/// held value of a tag that is not finite, and the REP copy is changed under one lock hold, so a reader sees one tick.
fn store_snapshot(
    model: &mut Model,
    sh: &Mutex<Shared>,
    out: Option<&mut Vec<(String, Value)>>,
    same_names: bool,
    health: Option<[(&'static str, Value); 4]>,
) {
    let mut shared = lock(sh);
    let health = health.into_iter().flatten();
    let n = if same_names {
        // Both copies already hold the model's names (and the health names after them): move values only, with no
        // `Vec` of the whole snapshot.
        let n = model.fill_values(&mut shared.snap);
        for (d, h) in shared.snap[n..].iter_mut().zip(health) {
            d.1 = h.1;
        }
        n
    } else {
        let mut now = model.snapshot();
        let n = now.len();
        now.extend(health);
        refresh(&mut shared.snap, &now);
        n
    };
    model
        .held
        .apply(&mut shared.snap[..n], |line| println!("{line}"));
    match out {
        Some(out) if same_names => {
            debug_assert_eq!(out.len(), shared.snap.len());
            for (d, s) in out.iter_mut().zip(&shared.snap) {
                d.1 = s.1;
            }
        }
        Some(out) => out.clone_from(&shared.snap),
        None => {}
    }
}

/// The REP copy as it is before the engine's first tick: `transport::serve` answers from it at once.
pub fn first_shared(model: &mut Model) -> Mutex<Shared> {
    let sh = Mutex::default();
    store_snapshot(model, &sh, None, false, None);
    sh
}

fn health_now() -> Option<[(&'static str, Value); 4]> {
    HEALTH_ON
        .load(Ordering::Relaxed)
        .then(|| lock(&HEALTH).values())
}

/// Fill the REP copy with the model as it stands after its last step, which no tick has stored yet: a plant that
/// `ferrofire break` stopped is read and published like this.
pub(crate) fn show_stopped(model: &mut Model, sh: &Mutex<Shared>) {
    store_snapshot(model, sh, None, false, health_now());
}

/// One engine tick: apply queued writes, store the snapshot for the REP side, then advance the model.
/// With `out`, the snapshot taken before the step is also copied into it (reusing its Strings).
/// `same_names`: both stored copies were filled from this model on an earlier tick, so their names and lengths are
/// trusted (model tags, then the health tags while `HEALTH_ON`). `HEALTH_ON` must not change once the engine runs.
fn engine_tick(
    model: &mut Model,
    sh: &Mutex<Shared>,
    out: Option<&mut Vec<(String, Value)>>,
    same_names: bool,
) {
    let writes = std::mem::take(&mut lock(sh).queue);
    let rejected = model.apply_writes(&writes);
    let applied = crate::clock::now().as_nanos() as u64;
    for tag in &rejected {
        println!("Warn: write to {tag} rejected");
    }
    store_snapshot(model, sh, out, same_names, health_now());
    model.step(model.dt);
    if STAMP.load(Ordering::Relaxed) {
        for l in stamp_lines(
            applied,
            crate::clock::now().as_nanos() as u64,
            &writes,
            &rejected,
        ) {
            println!("{l}");
        }
    }
}

/// Tick `k` (0-based): tick the engine, then publish its snapshot from the same thread on every `every`-th tick.
/// `snap` is the engine's copy of the snapshot for publishing, kept between ticks.
pub fn tick_and_publish(
    model: &mut Model,
    sh: &Mutex<Shared>,
    targets: &[Target],
    snap: &mut Vec<(String, Value)>,
    k: u64,
    every: u64,
) {
    let t = model.time;
    let publishing = k.is_multiple_of(every);
    // `snap` is only ever filled from the model, so once it holds a snapshot the names of both copies were checked
    let same_names = !snap.is_empty();
    engine_tick(model, sh, publishing.then_some(&mut *snap), same_names);
    if publishing {
        set_time(model, t);
        send(targets, snap, k, every);
    }
}

/// The model time of the snapshot that is published next, for the publishers that send it too.
fn set_time(model: &Model, t: f64) {
    #[cfg(feature = "elastic")]
    crate::elastic::provider::set_sim_time(t);
    if model.keeps_past() {
        crate::rewind::set_plant_time(t);
    }
}

/// The publish of tick `k`: `snap` to every target and to the viewers (`top`, the ground-truth page).
fn send(targets: &[Target], snap: &[(String, Value)], k: u64, every: u64) {
    thread_local!(static SENT: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) });
    SENT.with_borrow_mut(|sent| {
        publish_all(targets, snap, k / every, sent);
        let now = Instant::now();
        if crate::top::take_fill() {
            crate::top::publish(snap.iter(), now); // a viewer just came: give it every tag, not only this tick's chunk
        } else {
            crate::top::publish(sent.iter().map(|&i| &snap[i]), now);
        }
    });
}

/// Record one finished tick in the health tags (and log an overrun line), `lag` being how far behind its due time it ended.
pub fn record_health(model: &Model, started: Instant, lag: Duration) {
    let now = Instant::now();
    let line = lock(&HEALTH).record(now - started, lag, model.dt, model.converged(), now);
    if let Some(line) = line {
        println!("{line}");
    }
}

/// Engine: tick in real time (one model step per `dt` of wall clock) until `STOP`. While `ferrofire rewind` or `ferrofire break`
/// holds the plant the ticks go on and publish the same snapshot again, so the counters rise, the lag stays what it was, no
/// receiver sees silence and nothing is left to catch up with afterwards.
pub fn engine(model: &mut Model, sh: &Mutex<Shared>, targets: &[Target], every: u64) {
    let mut t0 = Instant::now();
    let mut k = 0u64;
    let mut snap = vec![];
    let mut desk = crate::rewind::desk();
    while !STOP.load(Ordering::SeqCst) {
        let started = Instant::now();
        let turn = desk.turn(model, sh);
        if let Turn::Back = turn {
            // the tick that had this plant time, so the same ticks publish again; it is due when this one was, so a lag stays
            let n = (model.time / model.dt).round() as u64;
            t0 += Duration::from_secs_f64((k - n) as f64 * model.dt);
            k = n;
        }
        match turn {
            Turn::Held | Turn::Stopped if !k.is_multiple_of(every) => {}
            Turn::Held => send(targets, &snap, k, every),
            Turn::Stopped => {
                snap.clone_from(&lock(sh).snap);
                set_time(model, model.time);
                send(targets, &snap, k, every);
            }
            Turn::Run | Turn::Back => {
                tick_and_publish(model, sh, targets, &mut snap, k, every);
                desk.ran(model, sh);
            }
        }
        k += 1;
        let due = t0 + Duration::from_secs_f64(k as f64 * model.dt);
        let now = Instant::now();
        record_health(model, started, now.saturating_duration_since(due));
        if let Some(d) = due.checked_duration_since(now) {
            std::thread::sleep(d);
        }
    }
}

fn targets_of(plan: Plan, order: &[String], n: u64) -> Result<Vec<Target>, String> {
    plan.into_iter()
        .map(|(ep, tags)| {
            let out = transport::publisher(&ep)?;
            Ok(match tags {
                None => Target::all_spread(out, n),
                Some(t) => Target::slice(out, t.into_iter().collect(), order),
            })
        })
        .collect()
}

/// The Elasticsearch export (`--config` with an enabled `[elastic]` section), as one more publish target.
#[cfg(feature = "elastic")]
fn elastic_target(a: &RunArgs) -> Result<Option<Target>, String> {
    let Some(config) = a.config.as_deref() else {
        return Ok(None);
    };
    let publish = a.publish.as_deref().unwrap_or(transport::DEFAULT_PUBLISH);
    let es = crate::elastic::provider::from_file(config, &a.server, publish)?;
    Ok(es.map(|es| Target::all(Box::new(es))))
}

#[cfg(not(feature = "elastic"))]
fn elastic_target(_: &RunArgs) -> Result<Option<Target>, String> {
    Ok(None)
}

/// The model's publish slices followed by the `--publish-tags` ones, each resolved against the model's directory.
fn resolved_slices(
    a: &RunArgs,
    model: &Model,
    base: Option<&std::path::Path>,
) -> Result<Vec<Slice>, String> {
    let cli = a.slices.iter().map(|s| parse_slice(s));
    let specs = model.publish_slices.iter().cloned().map(Ok).chain(cli);
    specs
        .map(|s: Result<SliceSpec, String>| resolve_slice(&s?, base))
        .collect()
}

/// Open the model's hardware devices unless `--no-hardware`.
fn start_hardware(a: &RunArgs, model: &mut Model) {
    if a.no_hardware || model.hardware_count() == 0 {
        return;
    }
    model.enable_hardware();
    println!(
        "Info: ferrofire run: driving {} hardware device(s); --no-hardware turns them off",
        model.hardware_count()
    );
}

/// `meta` with the health tags added (and the engine told to serve them) when `on`; a model's own `ferrofire.*` tag is refused then.
fn health_meta(meta: Meta, on: bool) -> Result<Meta, String> {
    HEALTH_ON.store(on, Ordering::Relaxed);
    if !on {
        return Ok(meta);
    }
    if let Some(t) = meta.tags.iter().find(|t| t.starts_with("ferrofire.")) {
        return Err(format!("tag {t} is reserved for provider health"));
    }
    Ok(meta.with_health())
}

/// The model, its publish period and its REP tag list, as `run` was asked for them.
fn load_run(a: &RunArgs) -> Result<(Model, f64, Meta), String> {
    let mut model = load_model(a.path())?;
    if a.rewind {
        let bytes = model.keep_past().map_err(|e| format!("--rewind: {e}"))?;
        println!(
            "Info: rewind: keeping the last {} s, at most {:.1} MB",
            crate::model::BACK,
            bytes as f64 / 1e6
        );
    }
    let period = publish_period(a.rate, &model)?;
    let meta = health_meta(Meta::of(&model), !a.no_health_tags)?;
    Ok((model, period, meta))
}

/// Say so when the bundle this executable carries holds a bench result from another host.
fn warn_bench() {
    let bundled = std::env::current_exe()
        .ok()
        .and_then(|e| crate::bundle::embedded(&e).ok()?);
    let report = bundled.and_then(|b| b.bench());
    if let Some(w) = bench_warning(report.as_ref(), &crate::bench::host()) {
        println!("{w}");
    }
}

fn run(a: RunArgs) -> Result<(), String> {
    STAMP.store(a.stamp_writes, Ordering::Relaxed);
    let (mut model, period, meta) = load_run(&a)?;
    warn_bench();
    let base = a.path().and_then(|p| std::path::Path::new(p).parent());

    let slices = resolved_slices(&a, &model, base)?;
    let full = full_period(a.full_rate, &model);
    let n = full_every(period, full)?;
    let plan = plan(a.publish.as_deref(), slices, &meta.tags)?;
    let mut targets = targets_of(plan, &meta.tags, n)?;
    targets.extend(elastic_target(&a)?);
    let sh = Arc::new(first_shared(&mut model));
    install_signals();
    crate::log::start("run");
    crate::gt::start(a.gt_addr.as_deref(), a.gt_stale_after)?;

    let sh2 = sh.clone();
    let rep_t = transport::serve(&a.server, Box::new(move |req| handle(req, &meta, &sh2)))?;
    println!(
        "Info: ferrofire run: {} dt={}s; REP {}; {} every {period}s{}",
        a.path().unwrap_or(""),
        model.dt,
        a.server,
        targets
            .iter()
            .map(|t| t.out.describe())
            .collect::<Vec<_>>()
            .join("; "),
        full.filter(|_| n > 1)
            .map_or(String::new(), |f| format!(", full set every {f}s"))
    );
    start_hardware(&a, &mut model);
    let every = ((period / model.dt).round() as u64).max(1);
    let ran = crate::helics::run_engine(&a.helics, a.path(), &mut model, &sh, &targets, every);
    let _ = rep_t.join();
    model.stop_hardware();
    crate::log::stop();
    println!("Info: stopped");
    ran
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The engine trusts the names in the REP copy from then on, so a stop before the first tick must fill in all of them.
    #[test]
    fn a_stop_before_the_first_tick_shows_every_tag() {
        let plant =
            "version: 1\ndt: 1\nstates:\n  x: {ode: '1', init: 2}\noutputs:\n  x: {type: analog}\n";
        let (mut model, sh) = (Model::load(plant).unwrap(), Mutex::default());
        show_stopped(&mut model, &sh);
        assert_eq!(lock(&sh).snap, [("x".to_string(), Value::Analog(2.0))]);
    }
}
