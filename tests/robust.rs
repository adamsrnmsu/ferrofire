//! Nothing falls over: hostile requests, a panicking handler, lost replies, failing UDP sends, garbage datagrams.

use crate::common::ports;
use ferrofire::bennu::{frame, group_for, handle, Meta, Shared};
use ferrofire::datagram::{Quality, Receiver, Reject};
use ferrofire::model::Model;
use ferrofire::transport::{self, Publisher};
use ports::free_port;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn setup() -> (Meta, Mutex<Shared>) {
    let m = Model::load(include_str!("../data/models/waterway.yaml")).unwrap();
    let snap = m
        .snapshot()
        .into_iter()
        .map(|(t, v)| (t.to_string(), v))
        .collect();
    let sh = Shared {
        snap,
        queue: vec![],
    };
    (Meta::of(&m), Mutex::new(sh))
}

/// xorshift64*: a seeded generator, so a failure repeats.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

fn is_reply(r: &[u8]) -> bool {
    r.last() == Some(&0) && (r.starts_with(b"ACK=") || r.starts_with(b"ERR="))
}

#[test]
fn every_kind_of_bad_request_gets_one_err_naming_the_problem() {
    let (meta, sh) = setup();
    let h = |b: &[u8]| String::from_utf8(handle(b, &meta, &sh)).unwrap();
    let big = format!("WRITE={}", "a:1,".repeat(500_000));
    for (req, names) in [
        (&b""[..], "Malformed"),
        (b"\0", "Malformed"),
        (b"=", "Unknown command"),
        (b"READ=", "not found"),
        (b"WRITE=lowervalve.open:abc", "lowervalve.open"),
        (b"WRITE=lowervalve.open:", "lowervalve.open"),
        (b"WRITE=nope:1", "nope"),
        (b"WRITE=:1", "Tag ''"),
        (b"WRITE=lowervalve.open", "Malformed point"),
        (b"WRITE=lowervalve.open:nan", "lowervalve.open"),
        (b"WRITE=lowervalve.open:inf", "lowervalve.open"),
        (b"\xff\xfe\x00\x80", "UTF-8"),
        (big.as_bytes(), "too large"),
    ] {
        let r = h(req);
        assert!(r.starts_with("ERR="), "{req:?} -> {r}");
        assert!(r.contains(names), "{req:?} -> {r}");
        assert!(r.len() < 300 && r.ends_with('\0'), "{r}");
    }
    assert!(
        sh.lock().unwrap().queue.is_empty(),
        "no bad write was queued"
    );
}

#[test]
fn a_misspelt_tag_is_an_err_that_suggests_the_right_one() {
    let (meta, sh) = setup();
    let h = |s: &str| String::from_utf8(handle(s.as_bytes(), &meta, &sh)).unwrap();
    for req in [
        "WRITE=lowervalve.opn:1",
        "READ=lock.hieght",
        "READ=lock.height,lock.hieght,",
    ] {
        let r = h(req);
        assert!(
            r.starts_with("ERR=") && r.contains("did you mean `"),
            "{req} -> {r}"
        );
    }
    assert!(h("WRITE=lowervalve.opn:1").contains("`lowervalve.open`"));
}

#[test]
fn random_bytes_never_panic_and_always_get_a_reply() {
    let (meta, sh) = setup();
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let seeds: [&[u8]; 4] = [
        b"READ=lock.height,lowervalve.open,\0",
        b"WRITE=lowervalve.open:1.000000,uppergate.open:true\0",
        b"QUERY=\0",
        b"write=a:b:c,,:,\0",
    ];
    for i in 0..20_000 {
        let mut req: Vec<u8> = if i % 2 == 0 {
            (0..rng.below(300)).map(|_| rng.next() as u8).collect()
        } else {
            let mut s = seeds[rng.below(seeds.len())].to_vec();
            for _ in 0..1 + rng.below(4) {
                match rng.below(3) {
                    0 if !s.is_empty() => {
                        let at = rng.below(s.len());
                        s[at] = rng.next() as u8;
                    }
                    1 if !s.is_empty() => {
                        s.remove(rng.below(s.len()));
                    }
                    _ => s.insert(rng.below(s.len() + 1), b"=:,\0"[rng.below(4)]),
                }
            }
            s
        };
        req.truncate(1000);
        let r = handle(&req, &meta, &sh);
        assert!(is_reply(&r), "{req:?} -> {r:?}");
    }
}

/// Serve on a free port; another test may grab the port between the probe and the bind, so try a few.
fn serve_on(handler: impl Fn() -> transport::Handler) -> String {
    for _ in 0..20 {
        let ep = format!("tcp://127.0.0.1:{}", free_port());
        if transport::serve(&ep, handler()).is_ok() {
            return ep;
        }
    }
    panic!("no free port");
}

#[test]
fn a_panicking_handler_still_answers_and_the_next_request_works() {
    let ep = serve_on(|| {
        Box::new(|req| {
            if req.starts_with(b"BOOM") {
                panic!("handler bug");
            }
            b"ACK=\0".to_vec()
        })
    });
    let mut c = transport::requester(&ep, 2000).unwrap();
    let r = String::from_utf8(c.call(b"BOOM=lock.height").unwrap()).unwrap();
    assert!(
        r.starts_with("ERR=") && r.contains("BOOM=lock.height"),
        "{r}"
    );
    assert_eq!(c.call(b"READ=x").unwrap(), b"ACK=\0");
}

#[test]
fn a_multipart_request_gets_exactly_one_reply() {
    let ep = serve_on(|| Box::new(|_| b"ACK=\0".to_vec()));
    let s = zmq::Context::new().socket(zmq::REQ).unwrap();
    s.set_rcvtimeo(2000).unwrap();
    s.connect(&ep).unwrap();
    s.send_multipart(["QUERY=", "junk", "more"], 0).unwrap();
    let r = s.recv_multipart(0).unwrap();
    assert!(
        r.len() == 1 && r[0].starts_with(b"ERR=request has 3 frames"),
        "{r:?}"
    );
    s.send("QUERY=", 0).unwrap();
    assert_eq!(s.recv_bytes(0).unwrap(), b"ACK=\0");
}

#[test]
fn a_client_survives_a_lost_reply() {
    // a ROUTER stands in for a provider that swallows the first reply
    let ctx = zmq::Context::new();
    let router = ctx.socket(zmq::ROUTER).unwrap();
    router.bind("tcp://127.0.0.1:*").unwrap();
    let ep = router.get_last_endpoint().unwrap().unwrap();
    let t = std::thread::spawn(move || {
        for n in 0..2 {
            let m = router.recv_multipart(0).unwrap();
            if n == 1 {
                router
                    .send_multipart([&m[0][..], b"", b"ACK=7\0"], 0)
                    .unwrap();
            }
        }
    });
    let mut c = transport::requester(&ep, 300).unwrap();
    assert!(
        c.call(b"READ=a").is_err(),
        "lost reply: timeout, not a hang"
    );
    assert_eq!(
        c.call(b"READ=a").unwrap(),
        b"ACK=7\0",
        "next call is not wedged"
    );
    t.join().unwrap();
}

struct Counting(std::sync::atomic::AtomicUsize);
impl Publisher for Counting {
    fn publish(&self, _: &str) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
    fn describe(&self) -> String {
        "count".into()
    }
}

#[test]
fn udp_send_errors_are_counted_and_never_block_or_panic() {
    // port 0 is refused by the kernel (EINVAL): the same path as ENOBUFS or an unreachable network
    let p = transport::publisher("udp://127.0.0.1:0").unwrap();
    let t = Instant::now();
    for _ in 0..50 {
        p.publish("lock.height:5,lowervalve.open:0,");
    }
    assert!(t.elapsed() < Duration::from_secs(1));
    assert_eq!(p.dropped(), 50);
    let c = Counting(Default::default());
    assert_eq!(
        c.dropped(),
        0,
        "a publisher that cannot fail reports no drops"
    );
}

fn dgram(group: &str, body: &str) -> Vec<u8> {
    let mut b = body.as_bytes().to_vec();
    b.push(0);
    frame(group, &b)
}

#[test]
fn the_receiver_ignores_garbage_unknown_duplicate_and_old_datagrams() {
    let ep = "udp://239.0.0.1:40000";
    let g = group_for(ep);
    let mut r = Receiver::new(&g, ["a", "b"]);
    let ok = dgram(
        &g,
        "sim.t:1,a:1.5,b:true,x:9,_ff.seq:5,_ff.cyc:2,_ff.t:100,",
    );
    // unknown names are skipped, the pseudo-tags are consumed, true/false are 1/0
    assert_eq!(
        r.accept(&ok).unwrap(),
        vec![("a".to_string(), 1.5), ("b".to_string(), 1.0)]
    );
    assert_eq!(r.accept(&ok), Err(Reject::Stale), "duplicate");
    let old = dgram(&g, "a:2,_ff.seq:4,_ff.cyc:1,_ff.t:90,");
    assert_eq!(r.accept(&old), Err(Reject::Stale), "older cycle");
    let next = dgram(&g, "a:3,_ff.seq:6,_ff.cyc:3,_ff.t:110,");
    assert_eq!(r.accept(&next).unwrap(), vec![("a".to_string(), 3.0)]);
    // a provider restart: the counter starts over but the clock moved on
    let restart = dgram(&g, "a:4,_ff.seq:0,_ff.cyc:0,_ff.t:5000,");
    assert_eq!(r.accept(&restart).unwrap(), vec![("a".to_string(), 4.0)]);
    // not ours / not a datagram / cut short (no NUL) / empty
    assert_eq!(
        r.accept(&dgram("deadbeef", "a:1,")),
        Err(Reject::WrongGroup)
    );
    assert_eq!(r.accept(b"\xff\xff"), Err(Reject::Garbage));
    assert_eq!(r.accept(b""), Err(Reject::Garbage));
    // ww-9o1: no NUL and no last comma, as pybennu's HELICS provider sends it ("a:1,b:true" unchunked): every point counts
    let bare = dgram(&g, "a:123.5,b:false,_ff.seq:9,_ff.cyc:9,_ff.t:9999,");
    assert_eq!(
        r.accept(&bare[..bare.len() - 2]).unwrap(),
        vec![("a".to_string(), 123.5), ("b".to_string(), 0.0)]
    );
    // bad values and half pairs are skipped, the good pairs of the same datagram survive
    let messy = dgram(&g, "a:zzz,b:,:3,,a,b:2,_ff.seq:10,_ff.cyc:9,_ff.t:9999,");
    assert_eq!(r.accept(&messy).unwrap(), vec![("b".to_string(), 2.0)]);
    // a stock provider sends no trailer: nothing to order by, everything is accepted
    let stock = dgram(&g, "a:7,");
    assert_eq!(r.accept(&stock).unwrap().len(), 1);
    assert_eq!(r.accept(&stock).unwrap().len(), 1);
}

/// Found by the fuzz job: any sender can put the largest number in `_ff.seq`.
#[test]
fn the_largest_sequence_number_is_a_number_like_any_other() {
    let g = group_for("udp://239.0.0.1:40000");
    let mut r = Receiver::new(&g, ["a"]);
    let at = |seq: u64| dgram(&g, &format!("a:1,_ff.seq:{seq},_ff.cyc:1,_ff.t:100,"));
    assert_eq!(r.accept(&at(u64::MAX)).unwrap().len(), 1);
    assert_eq!(r.accept(&at(u64::MAX)), Err(Reject::Stale), "repeat");
    // 255 behind the newest is late, 256 behind is too old
    assert_eq!(r.accept(&at(u64::MAX - 255)).unwrap().len(), 1);
    assert_eq!(r.accept(&at(u64::MAX - 256)), Err(Reject::Stale));
    assert_eq!(r.gaps(), 0);

    // 5, 6, 9, then a late 8: only 7 is missing
    let mut r = Receiver::new(&g, ["a"]);
    let gaps = [5, 6, 9, 8].map(|n| {
        r.accept(&at(n)).unwrap();
        r.gaps()
    });
    assert_eq!(gaps, [0, 0, 2, 1]);

    // two leaps over the whole range, with a restart between them
    let mut r = Receiver::new(&g, ["a"]);
    for (seq, t) in [(0, 1), (u64::MAX, 1), (0, 2), (u64::MAX, 2)] {
        let d = dgram(&g, &format!("a:1,_ff.seq:{seq},_ff.t:{t},"));
        assert_eq!(r.accept(&d).unwrap().len(), 1, "{seq} at {t}");
    }
    assert_eq!(r.gaps(), u64::MAX);
}

/// Anybody on the network can send one datagram with the largest numbers in its trailer.
#[test]
fn one_forged_datagram_does_not_shut_out_the_provider_for_good() {
    let g = group_for("udp://239.0.0.1:40000");
    let from = |n: u64| {
        let mut r = Receiver::new(&g, ["a"]);
        r.accept(&chunk(&g, n, n, "a:1,")).unwrap();
        r
    };
    let max = u64::MAX;
    let mut r = from(300);
    let forged = dgram(&g, &format!("a:9,_ff.seq:{max},_ff.cyc:{max},_ff.t:{max},"));
    r.accept(&forged).unwrap();
    // one late datagram that comes again and again says nothing
    for _ in 0..50 {
        assert_eq!(r.accept(&chunk(&g, 299, 299, "a:1,")), Err(Reject::Stale));
    }
    // 20 in a row that each follow the last one are the provider
    let took = |r: &mut Receiver, n: u64| r.accept(&chunk(&g, n, n, "a:2,")).is_ok();
    let first = (301..400).find(|&n| took(&mut r, n));
    assert_eq!(first, Some(319), "299 was the first of them");
    assert!((320..700).all(|n| took(&mut r, n)));
    assert_eq!(r.quality("a"), Some((Quality::Good, 0)));

    // a datagram that is not late starts the count again
    let mut r = from(1_000);
    for n in 0..60 {
        assert!(!took(&mut r, n), "{n}");
        if n % 15 == 0 {
            assert!(took(&mut r, 1_001 + n));
        }
    }

    // 256 behind is too far, so 744 is the 20th
    let mut r = from(1_000);
    assert_eq!((725..=744).find(|&n| took(&mut r, n)), Some(744));

    // only the cycle is forged: the next datagram counts
    let mut r = from(1);
    let forged = dgram(&g, &format!("a:9,_ff.seq:2,_ff.cyc:{max},_ff.t:1002,"));
    r.accept(&forged).unwrap();
    assert!(took(&mut r, 3));
    assert_eq!(r.quality("a"), Some((Quality::Good, 0)));
    // 255 cycles behind is late, 256 is not from this run
    for (cyc, ok) in [(745, false), (744, true), (0, true)] {
        let mut r = from(1_000);
        let d = dgram(&g, &format!("a:3,_ff.seq:1001,_ff.cyc:{cyc},_ff.t:2001,"));
        assert_eq!(r.accept(&d).is_ok(), ok, "{cyc}");
        assert_eq!(r.quality("a"), Some((Quality::Good, 0)), "{cyc}");
    }
}

/// ww-y87: a datagram captured from pybennu (bennu v2026.11.03 `Publisher`, endpoint udp://127.0.0.1:40000): RADIO frame, whole
/// points, a trailing comma and NO NUL. A ferrofire field device must run behind the stock provider, so it is accepted.
#[test]
fn a_real_pybennu_datagram_without_a_nul_is_accepted() {
    let d = include_bytes!("golden/pybennu-datagram.bin");
    assert_ne!(d.last(), Some(&0));
    let mut r = Receiver::new(
        "9ceaac3fa29ea7c",
        ["bus-1.active", "bus-1.voltage", "gen-1.mw", "nope"],
    );
    assert_eq!(
        r.accept(d).unwrap(),
        vec![
            ("bus-1.active".to_string(), 1.0),
            ("bus-1.voltage".to_string(), 1.00458),
            ("gen-1.mw".to_string(), 12.5)
        ]
    );
    // ww-9o1: the same datagram without its last comma (pybennu's unchunked HELICS/OPAL-RT/Siren publish) gives the same points
    assert_eq!(r.accept(&d[..d.len() - 1]).unwrap().len(), 3);
    // garbage after a NUL is a point with no `:`: skipped, the others count
    let mut junk = d.to_vec();
    junk.extend_from_slice(b"\0zz");
    assert_eq!(r.accept(&junk).unwrap().len(), 3);
    let mut mid = d.to_vec();
    mid.insert(d.len() - 6, 0);
    assert!(r.accept(&mid).map_or(true, |p| p.len() < 3));
}

fn chunk(g: &str, seq: u64, cyc: u64, body: &str) -> Vec<u8> {
    dgram(
        g,
        &format!("{body}_ff.seq:{seq},_ff.cyc:{cyc},_ff.t:{},", 1000 + seq),
    )
}

fn names(r: Result<Vec<(String, f64)>, Reject>) -> Vec<String> {
    r.unwrap().into_iter().map(|p| p.0).collect()
}

#[test]
fn reordered_chunks_of_one_cycle_all_apply_and_duplicates_do_not() {
    let g = group_for("udp://239.0.0.1:40000");
    let mut r = Receiver::new(&g, ["a", "b", "c"]);
    assert_eq!(names(r.accept(&chunk(&g, 2, 1, "c:3,"))), ["c"]);
    assert_eq!(
        names(r.accept(&chunk(&g, 0, 1, "a:1,"))),
        ["a"],
        "late, lower seq"
    );
    assert_eq!(names(r.accept(&chunk(&g, 1, 1, "b:2,"))), ["b"]);
    assert_eq!(
        r.accept(&chunk(&g, 1, 1, "b:2,")),
        Err(Reject::Stale),
        "repeat of a late seq"
    );
    assert_eq!(
        r.accept(&chunk(&g, 2, 1, "c:3,")),
        Err(Reject::Stale),
        "repeat of the newest seq"
    );
}

#[test]
fn a_late_old_cycle_does_not_overwrite_newer_values() {
    let g = group_for("udp://239.0.0.1:40000");
    let mut r = Receiver::new(&g, ["a", "b"]);
    r.accept(&chunk(&g, 2, 2, "a:20,")).unwrap();
    assert_eq!(r.accept(&chunk(&g, 0, 1, "a:10,")), Err(Reject::Stale));
    // per tag: b was never seen in cycle 2, so its cycle 1 value still counts
    assert_eq!(names(r.accept(&chunk(&g, 1, 1, "a:10,b:11,"))), ["b"]);
    // a seq far behind the newest is out of the window even if never seen
    r.accept(&chunk(&g, 10_000, 9, "a:90,")).unwrap();
    assert_eq!(r.accept(&chunk(&g, 5, 9, "b:1,")), Err(Reject::Stale));
}

#[test]
fn a_restarted_provider_is_still_detected_after_reordering() {
    let g = group_for("udp://239.0.0.1:40000");
    let mut r = Receiver::new(&g, ["a"]);
    r.accept(&chunk(&g, 7, 3, "a:1,")).unwrap();
    r.accept(&chunk(&g, 6, 3, "a:2,")).unwrap();
    // counters back at 0, clock moved on; seq 6 and cycle 3 are now new again
    let restart = dgram(&g, "a:9,_ff.seq:6,_ff.cyc:0,_ff.t:5000,");
    assert_eq!(names(r.accept(&restart)), ["a"]);
    assert_eq!(
        names(r.accept(&dgram(&g, "a:8,_ff.seq:7,_ff.cyc:1,_ff.t:5001,"))),
        ["a"]
    );
    // the counter of the new run can be where the old one was
    let again = dgram(&g, "a:7,_ff.seq:7,_ff.cyc:0,_ff.t:9000,");
    assert_eq!(names(r.accept(&again)), ["a"]);
    assert_eq!(r.quality("a"), Some((Quality::Good, 0)));
}

#[test]
fn shuffled_chunks_give_the_state_of_in_order_delivery() {
    let g = group_for("udp://239.0.0.1:40000");
    let tags = ["a", "b", "c", "d", "e", "f"];
    let all: Vec<Vec<u8>> = (0..12u64)
        .map(|seq| {
            let (cyc, i) = (seq / 3, (seq % 3) as usize * 2);
            let body = format!(
                "{}:{},{}:{},",
                tags[i],
                cyc * 10 + 1,
                tags[i + 1],
                cyc * 10 + 2
            );
            chunk(&g, seq, cyc, &body)
        })
        .collect();
    let state = |order: &[usize]| {
        let mut r = Receiver::new(&g, tags);
        let mut m = std::collections::BTreeMap::new();
        for &i in order {
            for (k, v) in r.accept(&all[i]).unwrap_or_default() {
                m.insert(k, v as i64);
            }
        }
        m
    };
    let in_order = state(&(0..12).collect::<Vec<_>>());
    let mut rng = Rng(7);
    for _ in 0..200 {
        // shuffle within a window of 4, as jitter does: never further than a cycle or two
        let mut order: Vec<usize> = (0..12).collect();
        for w in order.chunks_mut(4) {
            for i in (1..w.len()).rev() {
                w.swap(i, rng.below(i + 1));
            }
        }
        assert_eq!(state(&order), in_order, "{order:?}");
    }
}

#[test]
fn random_datagrams_never_panic_the_receiver() {
    let g = group_for("udp://239.0.0.1:40000");
    let mut r = Receiver::new(&g, ["a"]);
    let mut rng = Rng(42);
    for _ in 0..20_000 {
        let n = rng.below(120);
        let mut d: Vec<u8> = (0..n).map(|_| rng.next() as u8).collect();
        if rng.below(2) == 0 {
            let mut f = frame(&g, b"a:1,_ff.seq:1,_ff.cyc:1,_ff.t:1,\0");
            let at = rng.below(f.len());
            f.truncate(at.max(1));
            d = f;
        }
        let _ = r.accept(&d);
    }
}

#[test]
fn shared_state_survives_a_poisoned_lock() {
    let (meta, sh) = setup();
    let sh = Arc::new(sh);
    let s2 = sh.clone();
    let _ = std::thread::spawn(move || {
        let _g = s2.lock().unwrap();
        panic!("died holding the lock");
    })
    .join();
    let r = handle(b"READ=lock.height", &meta, &sh);
    assert_eq!(r, b"ACK=5\0");
}

// ---- startup validation: the file, the key, the tag, and what was probably meant ----

/// stderr of a failed `ferrofire run` and the model path.
fn run_bad(name: &str, yaml: &str, extra: &[&str]) -> (String, String) {
    let dir = std::env::temp_dir().join(format!("ff-robust-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("m.yaml");
    std::fs::write(&path, yaml).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ferrofire"))
        .arg("run")
        .arg(&path)
        .args(extra)
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    (err, path.to_str().unwrap().to_string())
}

#[test]
fn a_misspelt_yaml_key_names_the_file_and_the_key() {
    let (err, path) = run_bad("key", "version: 1\ndt: 0.1\nstpes: 3\n", &[]);
    assert!(err.contains(&path) && err.contains("stpes"), "{err}");
    let (err, _) = run_bad("key2", "version: 1\ndt: 0.1\nsubstep: 3\n", &[]);
    assert!(err.contains("did you mean `substeps`"), "{err}");
}

#[test]
fn a_misspelt_name_in_an_expression_suggests_the_right_one() {
    let y = "version: 1\ndt: 0.1\ninputs:\n  valve_open: {type: analog}\noutputs:\n  flow: {type: analog, expr: 'valve_opn * 2'}\n";
    let (err, path) = run_bad("expr", y, &[]);
    assert!(
        err.contains(&path)
            && err.contains("valve_opn")
            && err.contains("did you mean `valve_open`"),
        "{err}"
    );
}

#[test]
fn a_misspelt_publish_order_or_slice_tag_suggests_the_right_one() {
    let y = "version: 1\ndt: 0.1\ninputs:\n  valve_open: {type: analog}\noutputs:\n  flow: {type: analog, expr: 'valve_open * 2'}\npublish_order: [flw]\n";
    let (err, _) = run_bad("order", y, &[]);
    assert!(
        err.contains("flw") && err.contains("did you mean `flow`"),
        "{err}"
    );
    let ok = "version: 1\ndt: 0.1\ninputs:\n  valve_open: {type: analog}\noutputs:\n  flow: {type: analog, expr: 'valve_open * 2'}\n";
    let (err, _) = run_bad(
        "slice",
        ok,
        &["--publish-tags", "udp://127.0.0.1:41000=flwo"],
    );
    assert!(
        err.contains("flwo") && err.contains("did you mean `flow`"),
        "{err}"
    );
}

#[test]
fn the_pull_bridge_names_a_misspelt_tag_with_a_suggestion() {
    use ferrofire::transport::Requester;
    struct Fake;
    impl Requester for Fake {
        fn call(&mut self, _: &[u8]) -> Result<Vec<u8>, String> {
            Ok(b"ACK=lock.height,lowervalve.open,\0".to_vec())
        }
    }
    let e = ferrofire::pull::validate(&mut Fake, &["lock.hieght".to_string()]).unwrap_err();
    assert!(
        e.contains("lock.hieght") && e.contains("did you mean `lock.height`"),
        "{e}"
    );
}

#[test]
fn a_tag_goes_stale_after_missed_periods_and_recovers() {
    let g = group_for("udp://239.0.0.1:40000");
    let mut r = Receiver::new(&g, ["a", "b"]);
    assert_eq!(r.quality("a"), None);
    r.accept(&chunk(&g, 0, 1, "a:1,b:1,")).unwrap();
    assert_eq!(r.quality("a"), Some((Quality::Good, 0)));
    // b keeps its last value while a runs on: 2 missed periods is still good, 3 is stale (default)
    r.accept(&chunk(&g, 1, 2, "a:2,")).unwrap();
    r.accept(&chunk(&g, 2, 3, "a:3,")).unwrap();
    assert_eq!(r.quality("b"), Some((Quality::Good, 2)));
    r.accept(&chunk(&g, 3, 4, "a:4,")).unwrap();
    assert_eq!(r.quality("b"), Some((Quality::Stale, 3)));
    assert_eq!(r.quality("a"), Some((Quality::Good, 0)));
    r.set_stale_after(5);
    assert_eq!(r.quality("b"), Some((Quality::Good, 3)));
    r.accept(&chunk(&g, 4, 4, "b:9,")).unwrap();
    assert_eq!(r.quality("b"), Some((Quality::Good, 0)));
    // a datagram of subscribed-nothing still advances the cycle
    r.accept(&chunk(&g, 5, 9, "zz:1,")).unwrap();
    assert_eq!(r.quality("b"), Some((Quality::Stale, 5)));
}
