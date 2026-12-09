//! fdchan: field-device channel bench. One scripted provider (the fdmicro provider, copied) and N Modbus channels of the same device under test,
//! served by one process (N <modbus-server>s) or by N processes (one each). Every phase runs on all channels at once.
//!
//! `fdchan --layout T10.json --stack ferrofire-1p|ferrofire-np|stock-np --fd-host rtu --ports 502,503 --out /out/prefix [--secs 5] [--flips 30] [--rates 10,100]`
#[path = "../../control/src/modbus.rs"]
mod modbus;
use ferrofire::bennu::{chunk_message, cycle_bytes, frame, grow_sndbuf, group_for, parse_udp, send_all, sleep_until, trailer, udp_sender, with_nul, CHUNK, STOP, TRAILER_MAX};
use modbus::{bit, Mb};
use serde_json::Value;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const STREAM: &str = "udp://*;239.0.0.1:40000";
/// Room kept in each chunk for the counter piece (`cntNNN:NNNNNNNN,`) prepended to it.
const CNT_ROOM: usize = 24;
const TICKS: f64 = 100.0;

fn arg(a: &[String], k: &str, d: &str) -> String {
    a.iter().position(|x| x == k).and_then(|i| a.get(i + 1)).cloned().unwrap_or(d.into())
}

fn us(d: Duration) -> u64 {
    d.as_nanos() as u64
}

/// Nearest-rank quantile of a sorted slice.
fn q(v: &[u64], p: f64) -> f64 {
    match v.len() {
        0 => f64::NAN,
        n => v[((n as f64 * p).ceil() as usize).saturating_sub(1).min(n - 1)] as f64,
    }
}

// ---- layout -------------------------------------------------------------------------------------------------

struct Tag {
    name: String,
    binary: bool,
}

struct Layout {
    tags: Vec<Tag>,
    kmax: usize,
    hz: f64,
    n_ir: usize,
    n_di: usize,
}

fn load_layout(p: &str) -> Layout {
    let j: Value = serde_json::from_str(&std::fs::read_to_string(p).expect("layout")).expect("layout json");
    let tags: Vec<Tag> = j["tags"].as_array().unwrap().iter().map(|t| Tag { name: t["name"].as_str().unwrap().into(), binary: t["kind"] == "binary" }).collect();
    let n_di = tags.iter().filter(|t| t.binary).count();
    Layout { kmax: j["kmax"].as_u64().unwrap() as usize, hz: j["hz"].as_f64().unwrap(), n_ir: tags.len() - n_di, n_di, tags }
}

/// What the provider sends for tag `i` (a non-probe, non-counter tag) in cycle `c`; the final-state check recomputes it.
fn analog_at(i: usize, c: u64) -> f64 {
    ((i as u64 * 37 + c * 13) % 100_000) as f64 / 100.0
}
fn binary_at(i: usize, c: u64) -> bool {
    (i as u64 + c) % 2 == 0
}

// ---- scripted provider ----------------------------------------------------------------------------------------

#[derive(Default)]
struct Prov {
    on: AtomicBool,
    quit: AtomicBool,
    hz: AtomicU64,
    flip_every: AtomicU64,
    cyc: AtomicU64,
    /// Most and fewest datagrams (= counters in use) of any cycle since `set_stream`: every binary flips every cycle, so a cycle's text is 2 kB longer on one parity (L: 130 or 128 datagrams).
    chunks: AtomicU64,
    chunks_min: AtomicU64,
    sent: AtomicU64,
    dropped: AtomicU64,
    probe: AtomicBool,
    /// (flip id, send instant, new probe state) of every flip since the phase began.
    flips: Mutex<Vec<(usize, Instant, bool)>>,
    /// Every WRITE the REP saw: (arrival, body).
    writes: Mutex<Vec<(Instant, String)>>,
}

fn unix_ns() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64)
}

fn provider(p: Arc<Prov>, lay: Arc<Layout>) {
    let (iface, dest) = parse_udp(STREAM).expect("stream");
    let sock = udp_sender(iface.as_deref(), dest).expect("udp sender");
    let group = group_for(STREAM);
    let mut seq = 0u64;
    let mut deadline = Instant::now();
    let (mut cur_fe, mut next_flip, mut rng) = (0u64, 0u64, 99u64);
    while !p.quit.load(SeqCst) {
        if !p.on.load(SeqCst) {
            std::thread::sleep(Duration::from_millis(2));
            deadline = Instant::now();
            continue;
        }
        let period = Duration::from_secs_f64(1.0 / f64::from_bits(p.hz.load(SeqCst)));
        deadline += period;
        if deadline < Instant::now() {
            deadline = Instant::now(); // fell behind: do not burst to catch up
        }
        sleep_until(deadline, Duration::from_micros(200));
        let c = p.cyc.fetch_add(1, SeqCst) + 1;
        // flips come `fe` cycles apart plus a random 0..=fe, so they do not line up with any period inside the device (its 50 ms cycle, a 1 s refresh)
        let fe = p.flip_every.load(SeqCst);
        if fe != cur_fe {
            (cur_fe, next_flip) = (fe, c + fe);
        }
        let flip = fe > 0 && c >= next_flip;
        if flip {
            rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            next_flip = c + fe + (rng >> 33) % (fe + 1);
        }
        if flip {
            p.probe.fetch_xor(true, SeqCst);
        }
        let mut msg = format!("probe:{},", p.probe.load(SeqCst));
        for (i, t) in lay.tags.iter().enumerate().skip(1 + lay.kmax) {
            match t.binary {
                true => msg += &format!("{}:{},", t.name, binary_at(i, c)),
                false => msg += &format!("{}:{:.2},", t.name, analog_at(i, c)),
            }
        }
        let t_ns = unix_ns();
        let ds: Vec<Vec<u8>> = chunk_message(&msg, CHUNK - TRAILER_MAX - CNT_ROOM)
            .into_iter()
            .enumerate()
            .map(|(k, ch)| {
                assert!(k < lay.kmax, "cycle needs {} chunks, layout has {} counters", k + 1, lay.kmax);
                let mut b = format!("cnt{k}:{c},{ch}{}", trailer(seq + k as u64, c, t_ns)).into_bytes();
                b.push(0);
                frame(&group, &b)
            })
            .collect();
        seq += ds.len() as u64;
        p.chunks.fetch_max(ds.len() as u64, SeqCst);
        p.chunks_min.fetch_min(ds.len() as u64, SeqCst);
        grow_sndbuf(&sock, cycle_bytes(&ds));
        if flip {
            let mut f = p.flips.lock().unwrap();
            let id = f.len();
            f.push((id, Instant::now(), p.probe.load(SeqCst)));
        }
        let (dropped, _) = send_all(&ds, |d| sock.send_to(d, dest), |_| { std::thread::sleep(Duration::from_micros(200)); true }, Duration::from_millis(10));
        p.dropped.fetch_add(dropped, SeqCst);
        p.sent.fetch_add(ds.len() as u64 - dropped, SeqCst);
    }
}

fn start_rep(p: Arc<Prov>) {
    let handler = Box::new(move |req: &[u8]| {
        let t = Instant::now();
        p.writes.lock().unwrap().push((t, String::from_utf8_lossy(req).trim_end_matches('\0').to_string()));
        with_nul("ACK=".into())
    });
    ferrofire::transport::serve("tcp://*:5555", handler).expect("REP bind");
}

// ---- the device under test, seen from /proc ----------------------------------------------------------------------

struct Dev {
    pids: Vec<u32>,
}

#[derive(Clone, Copy, Default)]
struct Snap {
    cpu_ticks: u64,
    rss_kb: u64,
    hwm_kb: u64,
    in_dgrams: u64,
    rcvbuf_err: u64,
    t: Option<Instant>,
}

impl Dev {
    fn find(comm: &str) -> Dev {
        let pids = std::fs::read_dir("/proc").unwrap().filter_map(|e| e.ok()?.file_name().to_str()?.parse::<u32>().ok())
            .filter(|p| std::fs::read_to_string(format!("/proc/{p}/comm")).is_ok_and(|c| c.trim().starts_with(comm))).collect();
        Dev { pids }
    }
    fn snap(&self) -> Snap {
        let mut s = Snap { t: Some(Instant::now()), ..Default::default() };
        for p in &self.pids {
            if let Ok(st) = std::fs::read_to_string(format!("/proc/{p}/stat")) {
                let f: Vec<&str> = st.rsplit_once(')').map_or("", |x| x.1).split_whitespace().collect(); // f[0] = state (field 3)
                s.cpu_ticks += f.get(11).and_then(|x| x.parse::<u64>().ok()).unwrap_or(0) + f.get(12).and_then(|x| x.parse::<u64>().ok()).unwrap_or(0);
            }
            for l in std::fs::read_to_string(format!("/proc/{p}/status")).unwrap_or_default().lines() {
                let kb = |l: &str| l.split_whitespace().nth(1).and_then(|x| x.parse::<u64>().ok()).unwrap_or(0);
                if l.starts_with("VmRSS") { s.rss_kb += kb(l) } else if l.starts_with("VmHWM") { s.hwm_kb += kb(l) }
            }
        }
        if let Some(p) = self.pids.first() {
            let snmp = std::fs::read_to_string(format!("/proc/{p}/net/snmp")).unwrap_or_default();
            let udp: Vec<&str> = snmp.lines().filter(|l| l.starts_with("Udp:")).collect();
            if let [h, v] = udp[..] {
                let col = |n: &str| h.split_whitespace().position(|x| x == n).and_then(|i| v.split_whitespace().nth(i)?.parse::<u64>().ok()).unwrap_or(0);
                s.in_dgrams = col("InDatagrams");
                s.rcvbuf_err = col("RcvbufErrors");
            }
        }
        s
    }
}

struct Rec {
    rows: Vec<String>,
}

impl Rec {
    fn add(&mut self, phase: &str, variant: &str, metric: &str, v: f64) {
        println!("{phase} {variant} {metric} {v:.3}");
        self.rows.push(format!("{phase},{variant},{metric},{v:.4}"));
    }
    /// cpu (percent of one core), RSS and UDP counters of the device over [a, b].
    fn window(&mut self, phase: &str, variant: &str, a: Snap, b: Snap, sent: u64) {
        self.window2(phase, variant, a, b, b, sent);
    }
    /// As `window`, with the UDP counters read at `u` (a later snapshot, after the stream stopped and the queue drained).
    fn window2(&mut self, phase: &str, variant: &str, a: Snap, b: Snap, u: Snap, sent: u64) {
        let wall = b.t.unwrap().duration_since(a.t.unwrap()).as_secs_f64();
        self.add(phase, variant, "cpu_pct", (b.cpu_ticks - a.cpu_ticks) as f64 / TICKS / wall * 100.0);
        self.add(phase, variant, "rss_mb", b.rss_kb as f64 / 1024.0);
        self.add(phase, variant, "rss_hwm_mb", b.hwm_kb as f64 / 1024.0);
        self.add(phase, variant, "udp_in", (u.in_dgrams - a.in_dgrams) as f64);
        self.add(phase, variant, "udp_sent", sent as f64);
        self.add(phase, variant, "rcvbuf_errors", (u.rcvbuf_err - a.rcvbuf_err) as f64);
    }
    fn dist(&mut self, phase: &str, variant: &str, name: &str, mut v: Vec<u64>, scale: f64) {
        v.sort_unstable();
        for (m, p) in [("p50", 0.5), ("p95", 0.95), ("p99", 0.99)] {
            self.add(phase, variant, &format!("{name}_{m}"), q(&v, p) / scale);
        }
        self.add(phase, variant, &format!("{name}_max"), v.last().copied().unwrap_or(0) as f64 / scale);
        self.add(phase, variant, &format!("{name}_n"), v.len() as f64);
    }
}

#[allow(dead_code)]
fn connect_retry(mut f: impl FnMut() -> std::io::Result<()>, what: &str) {
    let end = Instant::now() + Duration::from_secs(60);
    while let Err(e) = f() {
        assert!(Instant::now() < end, "{what}: never came up: {e}");
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn set_stream(p: &Prov, on: bool, hz: f64, flip_every: u64) {
    p.hz.store(hz.to_bits(), SeqCst);
    p.flip_every.store(flip_every, SeqCst);
    p.flips.lock().unwrap().clear();
    p.chunks.store(0, SeqCst);
    p.chunks_min.store(u64::MAX, SeqCst);
    p.on.store(on, SeqCst);
}

// ---- fdchan: N Modbus channels ----------------------------------------------------------------------------------
//
// The same scripted provider as fdmicro (copied above); the device under test serves the same tags on N Modbus ports, either as ONE process
// with N `<modbus-server>`s (ferrofire) or as N processes with one server each (stock bennu can only run one modbus-server per process;
// ferrofire run the same way, as a control). Every phase runs on all N channels at once.

/// Wait until channel `k` shows the stream (counter register 30000 > 0). Returns which channels came up within 20 s.
fn wait_all(p: &Prov, host: &str, ports: &[u16]) -> Vec<bool> {
    let end = Instant::now() + Duration::from_secs(20);
    let mut ok = vec![false; ports.len()];
    while Instant::now() < end && !ok.iter().all(|x| *x) {
        std::thread::sleep(Duration::from_millis(100));
        for (i, &port) in ports.iter().enumerate() {
            if !ok[i] {
                ok[i] = p.cyc.load(SeqCst) > 0 && Mb::connect(host, port).and_then(|mut m| m.read_regs(30000, 1)).is_ok_and(|r| r[0] > 0);
            }
        }
    }
    ok
}

/// Stream-to-register on every channel at once: one tight FC2 poller per channel, the same probe flips. Pooled, per-channel and per-flip spread.
fn s2r_all(r: &mut Rec, raw: &mut Vec<String>, dev: &Dev, p: &Arc<Prov>, host: &str, ports: &[u16], hz: f64, flips: usize) {
    let every = ((hz * 0.3).round() as u64).max(1);
    let variant = format!("{hz}hz");
    set_stream(p, true, hz, 0);
    std::thread::sleep(Duration::from_millis(500));
    let mut mb0 = Mb::connect(host, ports[0]).expect("modbus");
    p.probe.store(bit(&mb0.read_bits(0, 1).unwrap(), 0), SeqCst);
    std::thread::sleep(Duration::from_millis(500)); // every channel now shows the current probe
    let done = Arc::new(AtomicBool::new(false));
    let barrier = Arc::new(std::sync::Barrier::new(ports.len() + 1));
    let handles: Vec<_> = ports.iter().map(|&port| {
        let (h, p, done, b) = (host.to_string(), p.clone(), done.clone(), barrier.clone());
        std::thread::spawn(move || {
            let mut mb = Mb::connect(&h, port).expect("modbus");
            let mut last = bit(&mb.read_bits(0, 1).unwrap(), 0);
            let (mut got, mut polls, mut unmatched) = (vec![None::<u64>; flips], 0u64, 0u64);
            b.wait();
            let t0 = Instant::now();
            while !done.load(SeqCst) {
                let Ok(v) = mb.read_bits(0, 1) else { break };
                let (bv, t) = (bit(&v, 0), Instant::now());
                polls += 1;
                if bv != last {
                    last = bv;
                    let f = p.flips.lock().unwrap();
                    match f.iter().rev().find(|x| x.2 == bv && x.1 <= t) {
                        Some(&(id, ts, _)) if id < flips && got[id].is_none() => got[id] = Some(us(t - ts)),
                        _ => unmatched += 1,
                    }
                }
            }
            (got, polls as f64 / t0.elapsed().as_secs_f64(), unmatched)
        })
    }).collect();
    barrier.wait();
    let (a, s0) = (dev.snap(), p.sent.load(SeqCst));
    p.flip_every.store(every, SeqCst);
    let limit = Instant::now() + Duration::from_secs_f64(flips as f64 * 2.0 * every as f64 / hz + 10.0);
    while p.flips.lock().unwrap().len() < flips && Instant::now() < limit {
        std::thread::sleep(Duration::from_millis(20));
    }
    p.flip_every.store(0, SeqCst);
    std::thread::sleep(Duration::from_secs(2));
    done.store(true, SeqCst);
    let b = dev.snap();
    let res: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    let sent = p.flips.lock().unwrap().len().min(flips);
    let (mut pooled, mut missed, mut spread, mut ch_p50) = (vec![], 0u64, vec![], vec![]);
    for (k, (got, _, _)) in res.iter().enumerate() {
        let mut mine: Vec<u64> = got[..sent].iter().flatten().copied().collect();
        missed += (sent - mine.len()) as u64;
        for (id, g) in got[..sent].iter().enumerate() {
            raw.push(format!("{variant},{k},{id},{}", g.map_or(-1, |x| x as i64)));
        }
        pooled.extend(&mine);
        mine.sort_unstable();
        ch_p50.push(q(&mine, 0.5));
    }
    for id in 0..sent {
        let seen: Vec<u64> = res.iter().filter_map(|x| x.0[id]).collect();
        if seen.len() == res.len() {
            spread.push(seen.iter().max().unwrap() - seen.iter().min().unwrap());
        }
    }
    r.add("s2r", &variant, "flips", sent as f64);
    r.add("s2r", &variant, "missed", missed as f64);
    r.add("s2r", &variant, "unmatched_changes", res.iter().map(|x| x.2).sum::<u64>() as f64);
    r.add("s2r", &variant, "polls_per_s_per_channel", res.iter().map(|x| x.1).sum::<f64>() / res.len() as f64);
    r.add("s2r", &variant, "worst_channel_p50_ms", ch_p50.iter().cloned().fold(0.0, f64::max) / 1e6);
    r.add("s2r", &variant, "best_channel_p50_ms", ch_p50.iter().cloned().fold(f64::INFINITY, f64::min) / 1e6);
    r.dist("s2r", &variant, "ms", pooled, 1e6);
    r.dist("s2r", &variant, "spread_ms", spread, 1e6);
    r.window("s2r", &variant, a, b, p.sent.load(SeqCst) - s0);
}

/// Read throughput: `per` clients on every channel, each in a tight loop of FC4 reads of `n` registers for `secs`.
fn reads_all(r: &mut Rec, dev: &Dev, p: &Prov, host: &str, ports: &[u16], per: usize, n: u16, secs: u64) {
    let variant = format!("c{per}x_n{n}");
    let clients: Vec<u16> = ports.iter().flat_map(|&pt| std::iter::repeat(pt).take(per)).collect();
    let barrier = Arc::new(std::sync::Barrier::new(clients.len() + 1));
    let handles: Vec<_> = clients.iter().map(|&port| {
        let (h, b) = (host.to_string(), barrier.clone());
        std::thread::spawn(move || {
            let (mut lat, mut errs) = (Vec::with_capacity(1 << 16), 0u64);
            let mut mb = Mb::connect(&h, port).ok();
            b.wait();
            let end = Instant::now() + Duration::from_secs(secs);
            while Instant::now() < end {
                let Some(m) = mb.as_mut() else { errs += 1; break };
                let t = Instant::now();
                match m.read_regs(30000, n) {
                    Ok(_) => lat.push(t.elapsed().as_nanos() as u64),
                    Err(_) => { errs += 1; mb = Mb::connect(&h, port).ok(); }
                }
            }
            (lat, errs)
        })
    }).collect();
    barrier.wait();
    let (a, s0) = (dev.snap(), p.sent.load(SeqCst));
    let res: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    let b = dev.snap();
    let per_ch: Vec<f64> = res.chunks(per).map(|c| c.iter().map(|x| x.0.len()).sum::<usize>() as f64 / secs as f64).collect();
    let all: Vec<u64> = res.iter().flat_map(|x| x.0.iter().copied()).collect();
    r.add("read", &variant, "req_per_s", all.len() as f64 / secs as f64);
    r.add("read", &variant, "min_channel_req_per_s", per_ch.iter().cloned().fold(f64::INFINITY, f64::min));
    r.add("read", &variant, "max_channel_req_per_s", per_ch.iter().cloned().fold(0.0, f64::max));
    r.add("read", &variant, "errors", res.iter().map(|x| x.1).sum::<u64>() as f64);
    r.dist("read", &variant, "us", all, 1e3);
    r.window("read", &variant, a, b, p.sent.load(SeqCst) - s0);
}

/// End state: stop the stream, then read every register and bit on every channel and compare with the last cycle sent.
fn end_state(r: &mut Rec, p: &Prov, lay: &Layout, host: &str, ports: &[u16]) {
    set_stream(p, true, lay.hz, 0);
    std::thread::sleep(Duration::from_millis(800));
    let nk = p.chunks_min.load(SeqCst) as usize;
    p.on.store(false, SeqCst);
    std::thread::sleep(Duration::from_secs(1));
    let c = p.cyc.load(SeqCst);
    let mut bad_total = 0u64;
    for &port in ports {
        let Ok(mut mb) = Mb::connect(host, port) else { bad_total += lay.tags.len() as u64; continue };
        let (mut regs, mut ir_at) = (vec![], 30000u16);
        while (ir_at as usize) < 30000 + lay.n_ir {
            let n = (30000 + lay.n_ir - ir_at as usize).min(120) as u16;
            match mb.read_regs(ir_at, n) { Ok(v) => regs.extend(v), Err(_) => break }
            ir_at += n;
        }
        let (mut di, mut bits) = (0u16, vec![]);
        while (di as usize) < lay.n_di {
            let n = (lay.n_di - di as usize).min(1900) as u16;
            match mb.read_bits(di, n) { Ok(v) => bits.extend((0..n as usize).map(|i| bit(&v, i))), Err(_) => break }
            di += n;
        }
        let (mut ai, mut bi, mut bad) = (0usize, 1usize, 0u64);
        for (i, t) in lay.tags.iter().enumerate().skip(1) {
            if t.binary {
                bad += (bits.get(bi) != Some(&binary_at(i, c))) as u64;
                bi += 1;
            } else if i <= lay.kmax {
                bad += (i <= nk && regs.get(ai) != Some(&(c as u16))) as u64;
                ai += 1;
            } else {
                let want = (analog_at(i, c) * 65.535).floor() as i64;
                bad += regs.get(ai).is_none_or(|&g| (g as i64 - want).abs() > 2) as u64;
                ai += 1;
            }
        }
        r.add("end", &format!("port{port}"), "bad_regs", bad as f64);
        bad_total += bad;
    }
    r.add("end", "-", "bad_regs_total", bad_total as f64);
    r.add("end", "-", "checked_per_channel", (lay.tags.len() - 1 - (lay.kmax - nk)) as f64);
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let lay = Arc::new(load_layout(&arg(&a, "--layout", "")));
    let (host, out, stack) = (arg(&a, "--fd-host", "rtu"), arg(&a, "--out", "/tmp/fdchan"), arg(&a, "--stack", "ferrofire"));
    let ports: Vec<u16> = arg(&a, "--ports", "502").split(',').filter_map(|x| x.parse().ok()).collect();
    let secs: u64 = arg(&a, "--secs", "5").parse().unwrap();
    let stream_secs: u64 = arg(&a, "--stream-secs", "15").parse().unwrap(); // long windows: cpu is counted in 10 ms ticks
    let flips: usize = arg(&a, "--flips", "30").parse().unwrap();
    let rates: Vec<f64> = arg(&a, "--rates", "10,100").split(',').filter_map(|x| x.parse().ok()).collect();
    let comm = if stack.starts_with("ferrofire") { "ferrofire" } else { "bennu-field-d" };
    let dev = Dev::find(comm);
    assert!(!dev.pids.is_empty(), "no process named {comm} in the shared PID namespace");
    let p = Arc::new(Prov { hz: AtomicU64::new(lay.hz.to_bits()), chunks_min: AtomicU64::new(u64::MAX), ..Default::default() });
    start_rep(p.clone());
    let (p2, l2) = (p.clone(), lay.clone());
    std::thread::spawn(move || provider(p2, l2));
    let (mut r, mut raw) = (Rec { rows: vec![] }, vec![]);
    r.add("meta", "-", "device_pids", dev.pids.len() as f64);
    r.add("meta", "-", "channels", ports.len() as f64);
    r.add("meta", "-", "tags", lay.tags.len() as f64);
    // idle, then the stream at each rate with no client
    std::thread::sleep(Duration::from_secs(2));
    let s = dev.snap();
    std::thread::sleep(Duration::from_secs(stream_secs));
    r.window("idle", "-", s, dev.snap(), 0);
    set_stream(&p, true, lay.hz, 0);
    let live = wait_all(&p, &host, &ports);
    r.add("meta", "-", "channels_live", live.iter().filter(|x| **x).count() as f64);
    if !live.iter().all(|x| *x) {
        eprintln!("channels never showed the stream: {:?}", ports.iter().zip(&live).filter(|x| !*x.1).map(|x| x.0).collect::<Vec<_>>());
        std::fs::write(format!("{out}.metrics.csv"), "phase,variant,metric,value\n".to_string() + &r.rows.join("\n") + "\n").unwrap();
        std::process::exit(3);
    }
    for &hz in &rates {
        set_stream(&p, true, hz, 0);
        std::thread::sleep(Duration::from_secs(2));
        let (s, s0) = (dev.snap(), p.sent.load(SeqCst));
        std::thread::sleep(Duration::from_secs(stream_secs));
        r.window("stream", &format!("{hz}hz"), s, dev.snap(), p.sent.load(SeqCst) - s0);
    }
    s2r_all(&mut r, &mut raw, &dev, &p, &host, &ports, lay.hz, flips);
    set_stream(&p, true, lay.hz, 0);
    let big = lay.n_ir.min(100) as u16;
    for per in [1, 4] {
        reads_all(&mut r, &dev, &p, &host, &ports, per, big, secs);
    }
    end_state(&mut r, &p, &lay, &host, &ports);
    std::fs::write(format!("{out}.metrics.csv"), "phase,variant,metric,value\n".to_string() + &r.rows.join("\n") + "\n").unwrap();
    std::fs::write(format!("{out}.s2r.csv"), "variant,channel,flip,delay_ns\n".to_string() + &raw.join("\n") + "\n").unwrap();
    p.quit.store(true, SeqCst);
    STOP.store(true, SeqCst);
}
