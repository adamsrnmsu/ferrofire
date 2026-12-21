//! Runtime bench harness: one timed loop for each solver and engine path. Not shipped (an example, not a bin).
//! Usage: perfbench MODE ARG N. See qa/bench/perf/README.md for the modes and the exact commands.
use ferrofire::bench::{moved, writables};
use ferrofire::bennu::{full_every, full_period, load_model, tick_and_publish, Shared, Target};
use ferrofire::model::Model;
use ferrofire::model::Value;
use ferrofire::power::case::*;
use ferrofire::power::{analyze, cpf, opf, pf, ptdf, Islands, Power};
use std::collections::HashSet;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// the engine tick plus publish to a loopback sink (what `ferrofire bench` times), N ticks, a write every 10th tick
fn publish(path: &str, n: usize) -> f64 {
    let model = load_model(Some(path)).unwrap();
    let sock = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    sock.set_read_timeout(Some(Duration::from_millis(100)))
        .unwrap();
    let port = sock.local_addr().unwrap().port();
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let f = stop.clone();
    let th = std::thread::spawn(move || {
        let mut b = vec![0u8; 65536];
        while !f.load(std::sync::atomic::Ordering::Relaxed) {
            let _ = sock.recv(&mut b);
        }
    });
    let ep = format!("udp://127.0.0.1:{port}");
    let k0 = full_every(model.dt, full_period(None, &model)).unwrap();
    let order: Vec<String> = model.tags().map(|(t, _)| t.to_string()).collect();
    let mut targets = vec![Target::all_spread(
        ferrofire::transport::publisher(&ep).unwrap(),
        k0,
    )];
    for s in model.publish_slices.iter().filter(|s| !s.tags.is_empty()) {
        targets.push(Target::slice(
            ferrofire::transport::publisher(&ep).unwrap(),
            s.tags.iter().cloned().collect::<HashSet<_>>(),
            &order,
        ));
    }
    let w = writables(&model);
    let mut model = model;
    let sh = Mutex::new(Shared::default());
    let mut snap = vec![];
    let t = Instant::now();
    for k in 0..n {
        if k % 10 == 0 {
            let j = k / 20;
            let restore = (k / 10) % 2 == 1;
            let wr = if !w.binary.is_empty() && j % 2 == 0 {
                let (tg, b) = &w.binary[j % w.binary.len()];
                (tg.clone(), Value::Binary(if restore { *b } else { !*b }))
            } else if !w.analog.is_empty() {
                let (tg, x, s) = &w.analog[j % w.analog.len()];
                (
                    tg.clone(),
                    Value::Analog(if restore { *x } else { moved(*x, s) }),
                )
            } else {
                continue;
            };
            sh.lock().unwrap().queue.push(wr);
        }
        tick_and_publish(&mut model, &sh, &targets, &mut snap, k as u64, 1);
    }
    let e = t.elapsed().as_secs_f64();
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    th.join().unwrap();
    e
}

fn ring(n: usize, sf: bool) -> String {
    let mut y = String::from("version: 2\ndt: 0.1\nblocks:\n");
    for i in 1..=n {
        let ty = if i == 1 { "slack" } else { "pv" };
        y += &format!("- {{id: bus_{i}, type: bus, params: {{number: {i}, type: {ty}, base_kv: 345, vm: 1.0}}}}\n");
        y += &format!("- {{id: gen_{i}, type: generator, params: {{pg: 10, pmax: 100, pmin: 0, qmax: 100, qmin: -100, vg: 1.0, h_s: 5}}}}\n");
        y += &format!("- {{id: load_{i}, type: load, params: {{p_mw: 10, q_mvar: 2}}}}\n");
        y += &format!("- {{id: line_{i}, type: line, params: {{r: 0.01, x: 0.05, rate: 500}}}}\n");
    }
    if sf {
        y += "- {id: sf, type: system_frequency, params: {}}\n- {id: o, type: output, params: {tag: hz}}\n";
    }
    y += "wires:\n";
    for i in 1..=n {
        let j = i % n + 1;
        y += &format!(
            "- {{from: bus_{i}.t, to: gen_{i}.t}}\n- {{from: bus_{i}.t, to: load_{i}.t}}\n"
        );
        y += &format!(
            "- {{from: bus_{i}.t, to: line_{i}.a}}\n- {{from: line_{i}.b, to: bus_{j}.t}}\n"
        );
    }
    if sf {
        y += "- {from: sf.hz, to: o.in}\n";
    }
    y
}

/// the field device receive path: N datagrams of 120 tags each (the stream chunk size) through `Receiver` into the `Store`
fn fdrecv(n: usize) -> f64 {
    use ferrofire::datagram::Receiver;
    use ferrofire::fd::{input, store};
    use ferrofire::model::Kind;
    const TAGS: usize = 480;
    let names: Vec<String> = (0..TAGS).map(|i| format!("feeder.bus{i}.v")).collect();
    let store = store::Store::new(store::Layout {
        points: names
            .iter()
            .map(|t| (t.clone(), Kind::Analog, None))
            .collect(),
        external: names
            .iter()
            .map(|t| (format!("t.{t}"), t.clone()))
            .collect(),
        internal: vec![],
    });
    let mut rx = Receiver::new("g", names.iter().map(String::as_str));
    let mut dgs = vec![];
    for (c, chunk) in names.chunks(120).enumerate() {
        let mut b: String = chunk.iter().map(|t| format!("{t}:1.2345,")).collect();
        b += &format!("_ff.seq:SEQ,_ff.cyc:CYC,_ff.t:5,_ff.c:{c},\0");
        dgs.push(b);
    }
    let frames: Vec<Vec<u8>> = (0..n)
        .map(|k| {
            let body = dgs[k % 4]
                .replace("SEQ", &k.to_string())
                .replace("CYC", &(k / 4).to_string());
            ferrofire::bennu::frame("g", body.as_bytes())
        })
        .collect();
    let t = Instant::now();
    for d in &frames {
        input::apply(&mut rx, &store, d, 1);
    }
    t.elapsed().as_secs_f64()
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (mode, arg, n) = (a[1].as_str(), a[2].as_str(), a[3].parse::<usize>().unwrap());
    let case = || load_file(std::path::Path::new(arg)).unwrap();
    let t = Instant::now();
    let mut sink = 0.0f64;
    match mode {
        "pf" | "pfq" => {
            let c = case();
            let o = pf::Opts {
                enforce_q_lims: mode == "pfq",
                max_it: 30,
                ..Default::default()
            };
            for _ in 0..n {
                let s = pf::runpf(&c, &o).unwrap();
                assert!(s.success);
                sink += s.case.bus[0][VM];
            }
        }
        "dcpf" => {
            let c = case();
            let o = pf::Opts {
                dc: true,
                ..Default::default()
            };
            for _ in 0..n {
                sink += pf::runpf(&c, &o).unwrap().case.bus[0][VA];
            }
        }
        "dcopf" => {
            let c = case();
            let g: Vec<String> = (0..c.gen.len()).map(|r| format!("g{r}")).collect();
            let b: Vec<String> = (0..c.branch.len()).map(|r| format!("b{r}")).collect();
            for _ in 0..n {
                sink += opf::dc_opf(&c, &g, &b).unwrap().gens.len() as f64;
            }
        }
        "n1" | "n1x" => {
            let p = Power::new_with(case(), Islands::Deenergize, (false, false), &[], &[]).unwrap();
            let s = p.snapshot();
            let th = if mode == "n1" {
                1
            } else {
                analyze::free_threads()
            };
            for _ in 0..n {
                let r = analyze::n_minus_1(&s, Duration::from_secs(3600), th);
                assert_eq!(r.not_run, 0);
                sink += r.rows.len() as f64;
            }
        }
        "report" => {
            let p = Power::new_with(case(), Islands::Deenergize, (false, false), &[], &[]).unwrap();
            let s = p.snapshot();
            for _ in 0..n {
                sink += analyze::report(&s).buses.len() as f64;
            }
        }
        "pv" => {
            let c = case();
            for _ in 0..n {
                sink += cpf::pv_curve(&c).unwrap().lam.len() as f64;
            }
        }
        "ptdf" => {
            let c = case();
            for _ in 0..n {
                sink += ptdf::dc_factors(&c).unwrap().branches().count() as f64;
            }
        }
        "tick" | "ring" | "ringsf" => {
            let y = match mode {
                "tick" => std::fs::read_to_string(arg).unwrap(),
                "ring" => ring(200, false),
                _ => ring(200, true),
            };
            let mut m = if mode == "tick" {
                Model::load_in(&y, std::path::Path::new(arg).parent()).unwrap()
            } else {
                Model::load(&y).unwrap()
            };
            println!("load {:?}", t.elapsed());
            let t2 = Instant::now();
            for _ in 0..n {
                m.step(m.dt);
            }
            println!("steps {:?}", t2.elapsed());
            sink += m.snapshot().len() as f64;
        }
        "pub" => {
            sink += publish(arg, n);
        }
        "fdrecv" => {
            sink += fdrecv(n);
        }
        _ => panic!("mode"),
    }
    let e = t.elapsed();
    let e = if mode == "pub" || mode == "fdrecv" {
        std::time::Duration::from_secs_f64(sink)
    } else if mode == "tick" || mode.starts_with("ring") {
        t.elapsed()
    } else {
        e
    };
    println!(
        "{mode} {arg} n={n} total {:.3}s per-op {:.3}ms sink {sink}",
        e.as_secs_f64(),
        e.as_secs_f64() * 1e3 / n as f64
    );
}
