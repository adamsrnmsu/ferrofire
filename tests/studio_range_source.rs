//! Where a write in the ledger of an RTU came from: the hub polls a gateway and an RTU whose ledgers are the real ones of a
//! field device. No sockets, no clock.
use crate::range_fake as fake;
use fake::*;
use ferrofire::fd::ledger::{Ledger, State};
use ferrofire::model::Value;
use ferrofire::opc::config::{Protocol, Rtu};
use ferrofire::studio::range::{Polled, Range, Route};
use ferrofire::studio::range_live::{Client, RangeEvent, RangeHub};
use ferrofire::studio::range_source::Source::{self, *};
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// A device as its control port shows it.
#[derive(Default)]
struct Dev {
    log: Ledger,
    uptime: u64,
    down: bool,
    /// How far its clock is off, in ms.
    skew: i64,
}

impl Dev {
    fn answer(&self, req: &str) -> Result<String, String> {
        if self.down {
            return Err("timed out".into());
        }
        let Some(since) = req.strip_prefix("LOG=") else {
            return Ok(format!(
                r#"ACK={{"provider_ok":true,"cycle":1,"uptime_ms":{}}}"#,
                self.uptime
            ));
        };
        let rows: Vec<_> = (self.log.since(since.parse().unwrap()).iter())
            .map(|e| {
                let mut row = json!({
                    "seq": e.seq, "t_ms": e.t_ms as i64 + self.skew, "by": e.by, "via": e.via, "tag": e.tag,
                    "value": match e.value { Value::Binary(b) => json!(b), Value::Analog(x) => json!(x) },
                    "state": e.state, "reason": e.reason,
                });
                if let Some(r) = e.repeat {
                    (row["first"], row["count"]) = (json!(r.first), json!(r.count));
                }
                row
            })
            .collect();
        Ok(format!("ACK={}", json!(rows)))
    }
}

/// A gateway `gw` that writes the points `set` and `run` of `rtu`.
struct World {
    h: Arc<RangeHub>,
    r: Range,
    devs: BTreeMap<&'static str, Arc<Mutex<Dev>>>,
    now: u64,
    /// The number of the last event read.
    last: u64,
    /// The `missed` events: the host and how many writes.
    missed: Vec<(String, u64)>,
    /// Each source that the events of a row gave, by host and by the first `seq` of the row.
    seen: BTreeMap<(String, u64), Vec<Source>>,
    _c: Client,
}

fn route(gateway: &str, tag: &str, point: &str) -> Route {
    Route {
        gateway: gateway.into(),
        tag: tag.into(),
        rtu: "rtu".into(),
        via: "modbus",
        point: point.into(),
        // the HMI scale of the gateway is not the range of the RTU: 500 is count 32767, and the RTU reads that as 49.99
        scale: (point == "set").then_some([(0.0, 1000.0), (0.0, 100.0)]),
    }
}

/// What the RTU holds when the gateway wrote `x` to `set`.
fn wire(x: f64) -> f64 {
    (x / 1000.0 * 65535.0 + 1e-6).floor() / 65535.0 * 100.0
}

fn world() -> World {
    let (h, f) = hub();
    let mut devs = BTreeMap::new();
    for host in ["gw", "gw2", "rtu"] {
        let d = Arc::new(Mutex::new(Dev {
            uptime: 60_000,
            ..Default::default()
        }));
        devs.insert(host, d.clone());
        f.on(&format!("tcp://{host}:1340"), move |req| {
            d.lock().unwrap().answer(req)
        });
    }
    f.on(REP, |_| Ok("ACK=set:0,run:0,".into()));
    let mut r = range(vec![
        ctl("gw", &[]),
        ctl("gw2", &[]),
        ctl("rtu", &["set", "run"]),
    ]);
    for n in r.nodes.iter_mut().filter(|n| n.host.starts_with("gw")) {
        n.role = "opc-gateway".into();
    }
    r.routes = vec![
        route("gw", "rtu.set", "set"),
        route("gw", "rtu.run/write", "run"),
    ];
    let c = h.client();
    h.connect(|| None);
    let mut w = World {
        h,
        r,
        devs,
        now: 0,
        last: 0,
        missed: vec![],
        seen: BTreeMap::new(),
        _c: c,
    };
    // what is written from here on is after the first read of both ledgers
    w.run(5_000);
    w
}

impl World {
    fn dev(&self, host: &str) -> std::sync::MutexGuard<'_, Dev> {
        self.devs[host].lock().unwrap()
    }

    /// One poll, half a second after the last one.
    fn poll(&mut self) {
        self.pass(500);
        self.h.tick(&self.r, self.now);
        self.h.retry(&self.r, self.now);
        for s in self.h.events_since(self.last).0 {
            self.last = s.n;
            match s.ev {
                RangeEvent::Write {
                    host,
                    seq,
                    first,
                    source,
                    ..
                } => {
                    let row = self.seen.entry((host, first.unwrap_or(seq))).or_default();
                    row.push(source);
                }
                RangeEvent::Missed { host, count } => self.missed.push((host, count)),
                _ => {}
            }
        }
    }

    /// `ms` go by without a poll.
    fn pass(&mut self, ms: u64) {
        self.now += ms;
        for d in self.devs.values() {
            d.lock().unwrap().uptime += ms;
        }
    }

    fn run(&mut self, ms: u64) {
        (0..ms / 500).for_each(|_| self.poll());
    }

    /// Long enough for every source to be known.
    fn settle(&mut self) {
        self.run(8_000);
    }

    /// The gateway takes a write of the HMI. Returns its `seq`.
    fn gateway(&self, tag: &str, v: Value) -> u64 {
        let log = &mut self.dev("gw").log;
        let seq = log.add("operator", "opcua", tag, v);
        log.set_state(seq, State::Acked, "local");
        seq
    }

    /// The RTU takes a write from the wire.
    fn rtu(&self, tag: &str, v: Value) {
        let log = &mut self.dev("rtu").log;
        let seq = log.add("modbus", "modbus", tag, v);
        log.set_state(seq, State::Acked, "");
    }

    /// A write of the HMI that goes all the way.
    fn hmi(&self, x: f64) {
        self.gateway("rtu.set", Value::Analog(x));
        self.rtu("set", Value::Analog(wire(x)));
    }

    /// The HMI writes the value that the gateway already holds: it folds such writes into one row.
    fn click(&self, x: f64) {
        (self.dev("gw").log).repeat("operator", "opcua", "rtu.set", Value::Analog(x));
    }

    /// A write that somebody on the network sends straight to the RTU.
    fn direct(&self, x: f64) {
        self.rtu("set", Value::Analog(wire(x)));
    }

    fn restart(&self, host: &str) {
        let mut d = self.dev(host);
        (d.log, d.uptime) = (Ledger::default(), 0);
    }

    /// The last source of each row of `host`, in the order of the ledger.
    fn sources(&self, host: &str) -> Vec<Source> {
        let of = self.seen.iter().filter(|((h, _), _)| h == host);
        of.map(|(_, s)| *s.last().unwrap()).collect()
    }

    /// Every source that a row was ever given.
    fn ever(&self, host: &str) -> Vec<Source> {
        let of = self.seen.iter().filter(|((h, _), _)| h == host);
        of.flat_map(|(_, s)| s.clone()).collect()
    }
}

/// 30 writes of the HMI and 30 straight to the RTU, one after the other, at different places between the polls. A direct
/// write is a value of its own, or the value that the HMI wrote two writes before (a replay).
fn sixty(w: &mut World) -> Vec<Source> {
    let mut want = vec![];
    for i in 0..30 {
        let x = f64::from(i) * 10.0;
        w.hmi(x);
        if i % 3 == 0 {
            w.poll();
        }
        w.direct(if i % 2 == 0 { x + 505.0 } else { x - 10.0 });
        want.extend([Hmi, NoSource]);
        if i % 4 == 0 {
            w.run(1_500);
        }
    }
    w.settle();
    want
}

#[test]
fn thirty_gateway_writes_and_thirty_direct_writes_get_sixty_right_sources() {
    let mut w = world();
    let want = sixty(&mut w);
    assert_eq!(want.len(), 60);
    assert_eq!(w.sources("rtu"), want);
    assert_eq!(w.sources("gw"), vec![Hmi; 30], "the rows of the gateway");
}

#[test]
fn a_clock_that_is_three_seconds_off_changes_nothing() {
    for (gw, rtu) in [(3_000, 0), (0, 3_000), (-3_000, 0), (-1_500, 1_500)] {
        let mut w = world();
        (w.dev("gw").skew, w.dev("rtu").skew) = (gw, rtu);
        let want = sixty(&mut w);
        assert_eq!(w.sources("rtu"), want, "skew {gw} and {rtu}");
    }
}

#[test]
fn traffic_of_the_gateway_alone_is_never_called_no_source() {
    let mut w = world();
    for i in 0..200 {
        w.hmi(f64::from(i % 7) * 100.0);
        let on = Value::Binary(i % 2 == 0);
        w.gateway("rtu.run/write", on);
        w.rtu("run", on);
        if i % 3 == 0 {
            w.poll();
        }
    }
    w.settle();
    assert_eq!(w.sources("rtu"), vec![Hmi; 400]);
    assert!(!w.ever("rtu").contains(&NoSource) && !w.ever("rtu").contains(&Changed));
}

#[test]
fn a_gateway_row_that_comes_late_turns_unknown_into_hmi() {
    let mut w = world();
    // each host is polled on its own: here the RTU answers first
    w.dev("gw").down = true;
    w.hmi(500.0);
    w.run(1_500);
    assert_eq!(w.sources("rtu"), [Unknown]);
    w.dev("gw").down = false;
    w.poll();
    assert_eq!(w.seen[&("rtu".into(), 1)], [Unknown, Hmi]);
    w.settle();
    assert_eq!(w.sources("rtu"), [Hmi]);
}

#[test]
fn a_direct_write_is_unknown_first_and_then_no_source_for_good() {
    let mut w = world();
    w.direct(500.0);
    w.run(2_500);
    assert_eq!(w.ever("rtu"), [Unknown], "the gateway row can still come");
    w.settle();
    assert_eq!(w.ever("rtu"), [Unknown, NoSource]);
    // the same value from the HMI is a write of its own
    w.hmi(500.0);
    w.settle();
    assert_eq!(w.sources("rtu"), [NoSource, Hmi]);
}

#[test]
fn another_value_at_the_place_of_a_gateway_write_was_changed_on_the_way() {
    let mut w = world();
    w.hmi(100.0);
    w.gateway("rtu.set", Value::Analog(200.0));
    w.direct(900.0);
    w.hmi(300.0);
    w.settle();
    assert_eq!(w.sources("rtu"), [Hmi, Changed, Hmi]);
    // one gateway write stands for one RTU write: the next one has no source
    w.gateway("rtu.set", Value::Analog(400.0));
    w.direct(910.0);
    w.direct(920.0);
    w.settle();
    assert_eq!(w.sources("rtu")[3..], [Changed, NoSource]);
}

#[test]
fn a_gateway_write_that_the_rtu_never_took_does_not_explain_a_later_one() {
    let mut w = world();
    w.gateway("rtu.set", Value::Analog(200.0));
    w.gateway("rtu.set", Value::Analog(300.0));
    w.rtu("set", Value::Analog(wire(300.0)));
    w.run(20_000);
    w.direct(200.0);
    w.settle();
    assert_eq!(w.sources("rtu"), [Hmi, NoSource]);
}

#[test]
fn a_write_that_a_newer_one_replaced_in_the_gateway_explains_nothing() {
    let mut w = world();
    // both orders: the poll sees the replaced write before it is rejected, or after
    for poll in [true, false] {
        let old = (w.dev("gw").log).add("operator", "opcua", "rtu.set", Value::Analog(200.0));
        if poll {
            w.poll();
        }
        let why = "replaced by a newer write";
        w.dev("gw").log.set_state(old, State::Rejected, why);
        w.direct(200.0);
        w.hmi(300.0);
        w.settle();
    }
    assert_eq!(w.sources("rtu"), [NoSource, Hmi, NoSource, Hmi]);
}

#[test]
fn a_direct_write_just_before_the_hmi_writes_the_same_value_is_the_one_with_no_source() {
    let mut w = world();
    w.direct(500.0);
    w.run(1_000);
    w.hmi(500.0);
    w.settle();
    assert_eq!(w.sources("rtu"), [NoSource, Hmi]);
}

#[test]
fn a_command_that_the_gateway_sent_once_for_two_clicks_does_not_explain_a_direct_write() {
    let mut w = world();
    w.hmi(500.0);
    w.click(500.0);
    w.settle();
    w.direct(500.0);
    w.settle();
    assert_eq!(w.sources("rtu"), [Hmi, NoSource]);
}

#[test]
fn a_gateway_write_that_is_still_to_go_down_counts_for_as_long_as_the_gateway_keeps_it() {
    // a new value waits until the RTU takes it; until then, another value is not that write
    let mut w = world();
    w.gateway("rtu.set", Value::Analog(200.0));
    w.run(20_000);
    w.direct(900.0);
    w.settle();
    w.direct(200.0);
    w.settle();
    assert_eq!(w.sources("rtu"), [NoSource, Hmi]);
    // the gateway gives up a repeat after 10 s
    w.click(200.0);
    w.run(20_000);
    w.direct(200.0);
    w.settle();
    assert_eq!(w.sources("rtu")[2..], [NoSource]);
}

#[test]
fn repeats_of_one_value_are_one_gateway_row_and_each_one_counts() {
    let mut w = world();
    w.hmi(500.0);
    // one row in the gateway, a row for each in the RTU
    for i in 0..12 {
        w.click(500.0);
        w.direct(500.0);
        if i % 5 == 0 {
            w.poll();
        }
    }
    w.settle();
    assert_eq!(w.sources("rtu"), vec![Hmi; 13]);
    // one more than the gateway sent
    w.direct(500.0);
    w.settle();
    assert_eq!(w.sources("rtu")[13], NoSource);
}

#[test]
fn a_row_of_the_rtu_that_stands_for_many_writes_shows_the_worst() {
    let mut w = world();
    w.hmi(500.0);
    let again = |w: &World| {
        (w.dev("rtu").log).repeat("modbus", "modbus", "set", Value::Analog(wire(500.0)));
    };
    for _ in 0..3 {
        w.click(500.0);
        again(&w);
    }
    w.settle();
    assert_eq!(w.sources("rtu"), [Hmi, Hmi]);
    again(&w);
    w.settle();
    assert_eq!(w.sources("rtu"), [Hmi, NoSource]);
    // it stays, also when the HMI repeats the value after it
    w.click(500.0);
    again(&w);
    w.settle();
    assert_eq!(w.sources("rtu"), [Hmi, NoSource]);
    // a new run, with the direct write a second before the one of the HMI
    w.hmi(600.0);
    let again = |w: &World| {
        (w.dev("rtu").log).repeat("modbus", "modbus", "set", Value::Analog(wire(600.0)));
    };
    again(&w);
    w.run(1_000);
    w.click(600.0);
    again(&w);
    w.settle();
    assert_eq!(w.sources("rtu")[2..], [Hmi, NoSource]);
}

#[test]
fn a_run_of_repeats_with_one_that_studio_cannot_judge_is_never_from_the_hmi() {
    let again = |w: &World| {
        (w.dev("rtu").log).repeat("modbus", "modbus", "set", Value::Analog(wire(500.0)));
    };
    let hmi = |w: &mut World| {
        w.click(500.0);
        again(w);
        w.settle();
    };
    // the gateway wrote so much between two polls that Studio cannot say whether it sent this one
    let mut w = world();
    w.hmi(500.0);
    hmi(&mut w);
    assert_eq!(w.sources("rtu"), [Hmi, Hmi]);
    again(&w);
    for i in 0..300 {
        w.gateway("other", Value::Analog(f64::from(i)));
    }
    w.settle();
    assert_eq!(w.sources("rtu"), [Hmi, Unknown]);
    hmi(&mut w);
    assert_eq!(w.sources("rtu"), [Hmi, Unknown]);

    // one came in on the control port of the gateway
    let mut w = world();
    w.hmi(500.0);
    (w.dev("gw").log).repeat("ryan", "tui", "rtu.set", Value::Analog(500.0));
    again(&w);
    w.settle();
    assert_eq!(w.sources("rtu"), [Hmi, Control]);
    hmi(&mut w);
    assert_eq!(w.sources("rtu"), [Hmi, Control]);

    // the run began before Connect
    let mut w = world();
    w.hmi(500.0);
    again(&w);
    w.settle();
    w.h.disconnect();
    w.h.connect(|| None);
    w.seen.clear();
    w.settle();
    hmi(&mut w);
    assert_eq!(w.sources("rtu"), [Unknown, Unknown]);
}

#[test]
fn a_flood_of_the_rtu_ledger_does_not_hide_a_direct_write() {
    let mut w = world();
    let last = |w: &World| {
        let seq = w.dev("rtu").log.since(0).last().unwrap().seq;
        ("rtu".to_string(), seq)
    };
    let mut rows = vec![];
    // before the flood, and not settled when it comes
    w.hmi(100.0);
    rows.push((last(&w), Hmi));
    w.direct(900.0);
    rows.push((last(&w), NoSource));
    w.poll();
    // the RTU has this one from the HMI, but it leaves the ledger
    w.hmi(150.0);
    for i in 0..300 {
        w.rtu("other", Value::Analog(f64::from(i)));
    }
    w.direct(910.0);
    rows.push((last(&w), NoSource));
    // the value of the lost one: it can be a replay
    w.direct(150.0);
    rows.push((last(&w), Unknown));
    w.poll();
    assert_eq!(w.missed, [("rtu".to_string(), 303 - 256)]);
    w.settle();
    w.hmi(200.0);
    rows.push((last(&w), Hmi));
    w.direct(920.0);
    rows.push((last(&w), NoSource));
    w.settle();
    for (row, want) in rows {
        assert_eq!(w.seen[&row].last(), Some(&want), "{row:?}");
    }
    assert_eq!(w.missed.len(), 1);
}

#[test]
fn a_direct_write_is_settled_through_a_flood_of_other_writes() {
    // no poll misses a row, but more than a thousand rows come before the source is known
    let mut w = world();
    w.direct(900.0);
    for i in 0..1_600 {
        w.rtu("other", Value::Analog(f64::from(i)));
        if i % 200 == 0 {
            w.poll();
        }
    }
    w.settle();
    assert_eq!(w.seen[&("rtu".to_string(), 1)], [Unknown, NoSource]);
    assert_eq!(w.missed, []);
}

#[test]
fn a_gateway_row_that_comes_after_the_flood_does_not_vouch_for_a_replay() {
    let mut w = world();
    w.dev("gw").down = true;
    w.hmi(150.0);
    for i in 0..300 {
        w.rtu("other", Value::Analog(f64::from(i)));
    }
    w.direct(150.0);
    let row = ("rtu".to_string(), 302);
    w.poll();
    w.dev("gw").down = false;
    w.settle();
    assert!(!w.seen[&row].contains(&Hmi), "{:?}", w.seen[&row]);
}

#[test]
fn a_gateway_that_does_not_answer_leaves_the_source_unknown_until_it_does() {
    let mut w = world();
    w.dev("gw").down = true;
    w.poll();
    w.hmi(100.0);
    w.direct(900.0);
    w.run(20_000);
    assert_eq!(w.ever("rtu"), [Unknown, Unknown]);
    w.dev("gw").down = false;
    w.settle();
    assert_eq!(w.sources("rtu"), [Hmi, NoSource]);
}

#[test]
fn a_gateway_that_was_never_read_leaves_the_source_unknown() {
    let mut w = world();
    // `gw2` can write the point too, and its ledger is not known
    w.r.routes.push(route("gw2", "x", "set"));
    w.dev("gw2").down = true;
    w.h.disconnect();
    w.h.connect(|| None);
    w.run(5_000);
    w.hmi(100.0);
    w.direct(900.0);
    w.run(20_000);
    assert_eq!(w.sources("rtu"), [Hmi, Unknown]);
}

#[test]
fn a_restart_of_either_device_makes_the_writes_around_it_unknown() {
    for host in ["gw", "rtu"] {
        let mut w = world();
        w.gateway("rtu.set", Value::Analog(100.0));
        w.poll();
        w.restart(host);
        w.direct(900.0);
        w.run(10_000);
        let ever = w.ever("rtu");
        assert!(ever.iter().all(|s| *s == Unknown), "{host}: {ever:?}");
        // and it works again after it
        w.hmi(200.0);
        w.direct(910.0);
        w.settle();
        assert_eq!(w.sources("rtu")[1..], [Hmi, NoSource], "{host}");
    }
}

/// The RTU is off: Studio cannot read it, and its ledger goes.
fn off_and_on(w: &mut World, off: impl FnOnce(&mut World)) {
    w.dev("rtu").down = true;
    off(w);
    w.restart("rtu");
    w.dev("rtu").down = false;
}

#[test]
fn a_click_on_a_value_that_is_still_to_go_down_leaves_the_write_in_the_gateway() {
    let mut w = world();
    w.gateway("rtu.set", Value::Analog(200.0));
    w.run(2_000);
    w.click(200.0);
    w.run(18_000);
    // the link is back, and the gateway sends the value once
    w.rtu("set", Value::Analog(wire(200.0)));
    w.settle();
    assert_eq!(w.ever("rtu"), [Hmi]);
    w.direct(200.0);
    w.settle();
    assert_eq!(w.sources("rtu"), [Hmi, NoSource]);
}

#[test]
fn a_write_that_waited_long_still_counts_when_the_next_one_comes_before_the_rtu_is_read() {
    let mut w = world();
    w.gateway("rtu.set", Value::Analog(200.0));
    w.run(15_000);
    // the link is back, and both go down between two polls
    w.rtu("set", Value::Analog(wire(200.0)));
    w.hmi(300.0);
    w.settle();
    assert_eq!(w.ever("rtu"), [Hmi, Hmi]);
}

#[test]
fn rows_that_studio_reads_before_those_of_the_gateway_take_no_older_gateway_write() {
    // no page is open for a while, or Studio reads only the gateway
    for closed in [true, false] {
        let mut w = world();
        // three that never went down, then two that did
        for x in [400.0, 500.0, 600.0] {
            w.gateway("rtu.set", Value::Analog(x));
        }
        w.hmi(100.0);
        w.hmi(200.0);
        w.poll();
        if closed {
            w.pass(25_000);
        } else {
            w.dev("rtu").down = true;
            w.run(4_000);
            w.dev("rtu").down = false;
        }
        for x in [400.0, 500.0, 600.0] {
            w.hmi(x);
        }
        // the RTU answers first
        w.dev("gw").down = true;
        w.poll();
        w.dev("gw").down = false;
        w.settle();
        assert_eq!(w.sources("rtu"), [Hmi; 5], "closed: {closed}");
    }
}

#[test]
fn a_click_after_the_rtu_has_the_write_is_a_write_of_its_own() {
    let mut w = world();
    w.hmi(500.0);
    w.poll();
    // the link goes down for a moment, so the gateway sends the click late
    w.click(500.0);
    w.run(5_000);
    w.direct(500.0);
    w.settle();
    assert_eq!(w.sources("rtu"), [Hmi, Hmi]);
}

#[test]
fn each_gateway_of_a_point_keeps_the_write_that_it_still_has_to_send() {
    let mut w = world();
    w.r.routes.push(route("gw2", "x", "set"));
    w.gateway("rtu.set", Value::Analog(200.0));
    w.run(1_000);
    (w.dev("gw2").log).add("operator", "opcua", "x", Value::Analog(300.0));
    w.run(20_000);
    w.rtu("set", Value::Analog(wire(200.0)));
    w.rtu("set", Value::Analog(wire(300.0)));
    w.settle();
    assert_eq!(w.sources("rtu"), [Hmi, Hmi]);
}

#[test]
fn a_write_that_waits_in_the_gateway_while_the_rtu_is_off_comes_from_the_hmi() {
    // the gateway tries again up to 30 s after the RTU is back, or before Studio reads the RTU
    for late in [6_000, 0] {
        let mut w = world();
        off_and_on(&mut w, |w| {
            w.run(5_000);
            w.gateway("rtu.set", Value::Analog(200.0));
            w.run(5_000);
        });
        w.run(late);
        w.rtu("set", Value::Analog(wire(200.0)));
        w.settle();
        assert_eq!(w.ever("rtu"), [Hmi], "{late}");
        // it is used up
        w.direct(200.0);
        w.settle();
        assert_eq!(w.sources("rtu"), [Hmi, NoSource], "{late}");
    }
}

#[test]
fn a_write_that_the_rtu_may_have_had_before_it_went_off_is_unknown() {
    let mut w = world();
    w.gateway("rtu.set", Value::Analog(200.0));
    off_and_on(&mut w, |w| w.run(10_000));
    w.run(6_000);
    w.rtu("set", Value::Analog(wire(200.0)));
    w.direct(900.0);
    w.settle();
    assert_eq!(w.sources("rtu"), [Unknown, NoSource]);
}

#[test]
fn a_write_that_the_gateway_held_at_connect_and_sends_later_is_not_called_no_source() {
    let mut w = world();
    w.gateway("rtu.set", Value::Analog(200.0));
    w.h.disconnect();
    w.h.connect(|| None);
    w.run(20_000);
    w.rtu("set", Value::Analog(wire(200.0)));
    w.direct(900.0);
    w.settle();
    assert_eq!(w.sources("rtu"), [Unknown, NoSource]);
}

#[test]
fn what_the_rtu_held_at_connect_does_not_use_up_a_write_that_the_gateway_still_has_to_send() {
    let mut w = world();
    w.direct(200.0);
    w.settle();
    w.h.disconnect();
    w.h.connect(|| None);
    w.seen.clear();
    // Studio reads the gateway, and the RTU only later
    w.dev("rtu").down = true;
    w.run(5_000);
    w.gateway("rtu.set", Value::Analog(200.0));
    w.run(1_000);
    w.dev("rtu").down = false;
    w.run(10_000);
    w.rtu("set", Value::Analog(wire(200.0)));
    w.settle();
    assert_eq!(w.ever("rtu"), [Unknown, Unknown]);
}

#[test]
fn what_the_gateway_held_at_connect_does_not_leave_a_new_write_of_the_hmi_for_a_direct_one() {
    let mut w = world();
    for x in [0.0, 100.0, 0.0, 100.0] {
        w.hmi(x);
    }
    w.h.disconnect();
    w.h.connect(|| None);
    w.seen.clear();
    // soon after Connect, while the old rows of the gateway can still be on their way: the HMI writes the same values again
    w.run(4_000);
    w.hmi(0.0);
    w.hmi(100.0);
    w.direct(0.0);
    w.settle();
    assert_eq!(w.sources("rtu")[4..], [Hmi, Hmi, NoSource]);
    assert_eq!(w.sources("rtu")[..4], [Unknown; 4]);
}

#[test]
fn a_direct_write_while_the_gateway_was_not_read_does_not_take_a_later_write_of_the_hmi() {
    let mut w = world();
    w.dev("gw").down = true;
    w.run(4_000);
    w.direct(950.0);
    w.run(5_500);
    // Studio reads the gateway again before the RTU has the new write
    w.gateway("rtu.set", Value::Analog(600.0));
    w.dev("gw").down = false;
    w.poll();
    w.rtu("set", Value::Analog(wire(600.0)));
    w.settle();
    assert_eq!(w.sources("rtu"), [NoSource, Hmi]);
    assert!(!w.ever("rtu").contains(&Changed));
}

#[test]
fn a_gateway_write_that_comes_after_all_is_not_called_no_source() {
    let mut w = world();
    // the link is down: the direct write looks like the one of the HMI with another value
    w.gateway("rtu.set", Value::Analog(200.0));
    w.run(1_000);
    w.direct(900.0);
    w.run(20_000);
    w.rtu("set", Value::Analog(wire(200.0)));
    w.settle();
    assert_eq!(w.sources("rtu"), [Changed, Unknown]);
    w.direct(200.0);
    w.settle();
    assert_eq!(w.sources("rtu")[2], NoSource);
}

/// The Modbus client of the gateway: it sends the newest value when the RTU answers, and a repeat only within 10 s.
struct Wire {
    /// What the gateway holds, what it sent or read last, and until when it still sends a repeat.
    tag: f64,
    last: f64,
    again: u64,
    /// When it tries again, and the pause after that.
    retry: (u64, u64),
}

/// 64-bit xorshift, so a seed gives the same run on each machine.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % sides
    }
}

/// Traffic of an HMI and of somebody who writes straight to the RTU, while the RTU, its link, the gateway and the page of Studio
/// go away at times, and a poll misses one of the two.
/// Returns `(from the HMI, last source)` of each row of the RTU.
fn storm(seed: u64) -> Vec<(bool, Source)> {
    let (mut w, mut d) = (world(), Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15)));
    let mut c = Wire {
        tag: 0.0,
        last: 0.0,
        again: 0,
        retry: (0, 1_000),
    };
    // what the RTU holds, until when its link, the RTU itself, the reads of the gateway and the page are away
    let (mut held, mut link, mut off, mut deaf, mut closed) = (0.0, 0, 0, 0, 0);
    let (mut truth, mut out, mut restarted) = (BTreeMap::new(), vec![], false);
    let took = |w: &World, held: &mut f64, x: f64| {
        let (v, log) = (Value::Analog(wire(x)), &mut w.dev("rtu").log);
        match *held == x {
            true => log.repeat("modbus", "modbus", "set", v),
            false => drop(log.add("modbus", "modbus", "set", v)),
        }
        *held = x;
        let e = log.since(0).pop().unwrap();
        e.repeat.map_or(e.seq, |r| r.first)
    };
    for step in 0..3_000 {
        let now = step * 100;
        if d.roll(300) == 0 {
            let until = now + 1_000 + d.roll(20_000);
            match d.roll(4) {
                0 => link = until,
                1 => deaf = until,
                2 => closed = until,
                _ => off = off.max(until),
            }
        }
        if off != 0 && now >= off {
            out.extend(rows(&mut w, &mut truth));
            w.restart("rtu");
            (held, off, restarted) = (0.0, 0, true);
        }
        w.dev("gw").down = now < deaf || d.roll(4) == 0;
        w.dev("rtu").down = off != 0 || d.roll(4) == 0;
        if d.roll(25) == 0 {
            let x = 100.0 * d.roll(9) as f64;
            if x == c.tag {
                w.click(x);
                c.again = now + 10_000;
            } else {
                w.gateway("rtu.set", Value::Analog(x));
                (c.tag, c.again) = (x, 0);
            }
        }
        if off == 0 && d.roll(60) == 0 {
            let id = took(&w, &mut held, 5.0 + 10.0 * d.roll(99) as f64);
            truth.insert(id, false);
        }
        if now >= c.retry.0 {
            if off != 0 || now < link {
                c.retry = (now + c.retry.1, (c.retry.1 * 2).min(30_000));
            } else {
                c.retry = (now, 1_000);
                if c.tag != c.last || now < c.again {
                    let id = took(&w, &mut held, c.tag);
                    truth.insert(id, true);
                }
                (c.tag, c.last, c.again) = (held, held, 0);
            }
        }
        match step % 5 {
            0 if now < closed => w.pass(500),
            0 => {
                // until Studio reads the RTU again, what it says is about the rows from before the restart
                if restarted && !w.dev("rtu").down {
                    (w.seen, restarted) = (BTreeMap::new(), false);
                }
                w.poll();
            }
            _ => {}
        }
    }
    (w.dev("gw").down, w.dev("rtu").down) = (false, false);
    w.settle();
    out.extend(rows(&mut w, &mut truth));
    out
}

/// The rows of the RTU that Studio saw, before their numbers start again.
fn rows(w: &mut World, truth: &mut BTreeMap<u64, bool>) -> Vec<(bool, Source)> {
    let seen = std::mem::take(&mut w.seen);
    let of = |id: &u64| Some(*seen.get(&("rtu".to_string(), *id))?.last().unwrap());
    let got = truth.iter().filter_map(|(id, hmi)| Some((*hmi, of(id)?)));
    let got = got.collect();
    truth.clear();
    got
}

#[test]
fn whatever_goes_away_a_write_of_the_hmi_is_never_red_and_a_direct_one_is_never_from_the_hmi() {
    let mut n = BTreeMap::new();
    for seed in 1..=40 {
        for (hmi, source) in storm(seed) {
            let wrong = match hmi {
                true => matches!(source, NoSource | Changed),
                false => source == Hmi,
            };
            assert!(!wrong, "seed {seed}: hmi {hmi}, {source:?}");
            *n.entry((hmi, source)).or_insert(0) += 1;
        }
    }
    // and unknown is the exception
    let share = |hmi, s| f64::from(n[&(hmi, s)]) / f64::from(n[&(hmi, Unknown)] + n[&(hmi, s)]);
    assert!(
        share(true, Hmi) > 0.9 && share(false, NoSource) > 0.7,
        "{n:?}"
    );
}

#[test]
fn a_restart_while_nobody_polled_is_seen_by_the_short_uptime() {
    let mut w = world();
    // up for longer than at the last poll, but not for as long as the time since then
    w.dev("gw").uptime = 1_000;
    w.poll();
    w.pass(60_000);
    w.restart("gw");
    w.pass(30_000);
    w.hmi(100.0);
    w.run(500);
    w.hmi(200.0);
    w.direct(900.0);
    w.settle();
    let got = w.sources("rtu");
    assert_eq!(got[..2], [Unknown, Hmi]);
    assert!(got[2] != Hmi);
}

#[test]
fn rows_that_left_the_ring_before_the_poll_make_the_source_unknown() {
    let mut w = world();
    w.hmi(100.0);
    w.poll();
    // 300 writes of another point between two polls: the ledger holds 256
    w.gateway("rtu.set", Value::Analog(200.0));
    for i in 0..300 {
        w.gateway("other", Value::Analog(f64::from(i)));
    }
    w.rtu("set", Value::Analog(wire(200.0)));
    w.run(20_000);
    assert_eq!(w.sources("rtu"), [Hmi, Unknown]);
    // the same with repeats, of which it holds 64
    w.gateway("rtu.set", Value::Analog(300.0));
    w.rtu("set", Value::Analog(wire(300.0)));
    w.poll();
    w.click(300.0);
    for i in 0..70 {
        let tag = format!("t{i}");
        (w.dev("gw").log).repeat("operator", "opcua", &tag, Value::Analog(0.0));
    }
    w.rtu("set", Value::Analog(wire(300.0)));
    w.run(20_000);
    assert_eq!(w.sources("rtu"), [Hmi, Unknown, Hmi, Unknown]);
}

#[test]
fn a_run_of_repeats_that_goes_on_past_hundreds_of_other_rows_is_still_counted_right() {
    let mut w = world();
    w.hmi(500.0);
    let again = |w: &World, host: &str, by: &str, via, tag: &str, x: f64| {
        (w.dev(host).log).repeat(by, via, tag, Value::Analog(x));
    };
    // in both ledgers one row keeps its first `seq` while 600 newer ones come, half of them runs of their own
    for i in 0..300 {
        w.click(500.0);
        again(&w, "rtu", "modbus", "modbus", "set", wire(500.0));
        w.gateway("other", Value::Analog(0.0));
        again(&w, "gw", "operator", "opcua", "other", 0.0);
        w.rtu("other", Value::Analog(0.0));
        again(&w, "rtu", "modbus", "modbus", "other", 0.0);
        if i % 5 == 0 {
            w.poll();
        }
    }
    w.settle();
    let run = &w.seen[&("rtu".to_string(), 2)];
    assert_eq!(run.last(), Some(&Hmi));
    assert!(!w.ever("rtu").contains(&NoSource), "{run:?}");
    // and no write of the gateway is left over that a direct one could pass for
    w.direct(500.0);
    w.settle();
    assert_eq!(w.sources("rtu").last(), Some(&NoSource));
}

#[test]
fn a_ring_that_is_full_with_nothing_missing_still_tells_the_source() {
    let mut w = world();
    w.hmi(300.0);
    w.poll();
    // an HMI that writes all its points again between two polls: 64 repeats, all that the ledger holds
    w.click(300.0);
    for i in 0..63 {
        let tag = format!("t{i}");
        (w.dev("gw").log).repeat("operator", "opcua", &tag, Value::Analog(0.0));
    }
    w.direct(300.0);
    w.settle();
    assert_eq!(w.sources("rtu"), [Hmi, Hmi]);
}

#[test]
fn a_write_that_no_gateway_maps_is_unknown() {
    let mut w = world();
    w.rtu("other", Value::Analog(1.0));
    // the point is mapped, but for Modbus
    (w.dev("rtu").log).add("dnp3", "dnp3", "set", Value::Analog(1.0));
    w.settle();
    assert_eq!(w.ever("rtu"), [Unknown, Unknown]);
}

/// An RTU `rtu` that `gw` speaks `protocol` with, as the gateway file says.
fn polled(protocol: Protocol) -> Polled {
    Polled {
        gateway: "gw".into(),
        rtu: Rtu {
            name: "rtu".into(),
            host: "rtu".into(),
            protocol,
            port: 502,
            unit: 1,
            scale: (0.0, 1000.0),
            master: 1,
            outstation: 1024,
            points: vec![],
        },
        host: "rtu".into(),
    }
}

#[test]
fn a_write_by_a_protocol_that_no_gateway_speaks_with_the_rtu_has_no_source() {
    let dnp3 = |w: &World, tag: &str| {
        let v = Value::Analog(0.0);
        (w.dev("rtu").log).add("dnp3", "dnp3", tag, v);
    };
    let mut w = world();
    w.r.polled = vec![polled(Protocol::Modbus)];
    dnp3(&w, "set");
    w.poll();
    // there is nothing to wait for, not even the gateway
    w.dev("gw").down = true;
    dnp3(&w, "other");
    w.poll();
    assert_eq!(w.ever("rtu"), [NoSource, NoSource]);
    // the gateway speaks Modbus, but it does not map this point: its file can be out of date
    w.rtu("other", Value::Analog(1.0));
    w.settle();
    assert_eq!(w.sources("rtu")[2..], [Unknown]);
    // a write on the control port is still one
    (w.dev("rtu").log).add("operator", "control", "set", Value::Analog(3.0));
    w.settle();
    assert_eq!(w.sources("rtu")[3..], [Control]);
    // and what the RTU held at Connect is history
    w.h.disconnect();
    w.h.connect(|| None);
    w.seen.clear();
    w.settle();
    assert_eq!(w.sources("rtu"), [Unknown, Unknown, Unknown, Control]);
}

#[test]
fn an_opc_ua_write_straight_to_an_rtu_is_not_from_the_hmi() {
    let opcua = |w: &World, x: f64| {
        (w.dev("rtu").log).add("mallory", "opcua", "set", Value::Analog(x));
    };
    // no gateway file names the RTU
    let mut w = world();
    opcua(&w, 1.0);
    w.settle();
    assert_eq!(w.ever("rtu"), [Unknown]);
    // the gateway speaks Modbus with it
    w.r.polled = vec![polled(Protocol::Modbus)];
    opcua(&w, 2.0);
    w.poll();
    assert_eq!(w.sources("rtu")[1..], [NoSource]);
    // and an OPC UA write to the gateway is still from the HMI
    w.gateway("rtu.set", Value::Analog(500.0));
    w.settle();
    assert_eq!(w.sources("gw"), [Hmi]);
}

#[test]
fn a_write_by_one_of_two_protocols_that_the_gateways_speak_is_not_called_no_source() {
    let mut w = world();
    w.r.polled = vec![polled(Protocol::Modbus), polled(Protocol::Dnp3)];
    (w.dev("rtu").log).add("dnp3", "dnp3", "set", Value::Analog(1.0));
    w.settle();
    assert_eq!(w.ever("rtu"), [Unknown]);
}

#[test]
fn a_value_that_is_no_number_is_unknown() {
    let mut w = world();
    w.rtu("set", Value::Analog(f64::NAN));
    w.settle();
    assert_eq!(w.sources("rtu"), [Unknown]);
}

#[test]
fn a_write_on_a_control_port_keeps_its_own_source() {
    let mut w = world();
    for via in ["tui", "control"] {
        (w.dev("rtu").log).add("ryan", via, "set", Value::Analog(1.0));
    }
    // on the control port of the gateway: it goes down to the RTU, and no HMI was in it
    (w.dev("gw").log).add("ryan", "tui", "rtu.set", Value::Analog(100.0));
    w.direct(100.0);
    w.settle();
    assert_eq!(w.sources("rtu"), [Control, Control, Control]);
    assert_eq!(w.sources("gw"), [Control]);
}

#[test]
fn a_dnp3_value_is_compared_as_the_float_on_the_wire() {
    let mut w = world();
    let r = &mut w.r.routes[0];
    (r.via, r.scale) = ("dnp3", None);
    let took = |w: &World, x: f64| {
        (w.dev("rtu").log).add("dnp3", "dnp3", "set", Value::Analog(x));
    };
    w.gateway("rtu.set", Value::Analog(500.1));
    took(&w, f64::from(500.1_f32));
    took(&w, 500.2);
    w.settle();
    assert_eq!(w.sources("rtu"), [Hmi, NoSource]);
}

#[test]
fn what_the_ledgers_held_at_connect_is_unknown() {
    let mut w = world();
    w.direct(900.0);
    w.settle();
    w.h.disconnect();
    w.h.connect(|| None);
    w.seen.clear();
    w.settle();
    assert_eq!(w.sources("rtu"), [Unknown]);
}
