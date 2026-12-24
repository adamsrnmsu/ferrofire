//! The scan cycle (SPEC 3.2/3.4): logic, then the queued external writes to the provider, then the device-local ones.

use super::ladder::Ladder;
use super::logic::Logic;
use super::store::Store;
use crate::model::Value;
use crate::transport::Requester;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

/// `(tag, point, value)`: a queued write as `Store::pending` returns it.
type Pending = (String, String, Value);

/// One `point:value` of a `WRITE=`: `true`/`false`, analog as C's `%f` (six decimals, `nan` in lower case).
pub fn item(point: &str, v: &Value) -> String {
    match v {
        Value::Binary(b) => format!("{point}:{b}"),
        Value::Analog(x) if x.is_nan() => format!("{point}:nan"),
        Value::Analog(x) => format!("{point}:{x:.6}"),
    }
}

/// The `WRITE=` request for some pending points (SPEC 3.3): `point:value,...`, NUL-terminated.
fn request(points: &[Pending]) -> Vec<u8> {
    let items: Vec<String> = points.iter().map(|(_, p, v)| item(p, v)).collect();
    let mut r = format!("WRITE={}", items.join(",")).into_bytes();
    r.push(0);
    r
}

/// One `<output>`: a REQ client to the provider's REP.
pub struct Output {
    req: Box<dyn Requester>,
    down: bool,
}

impl Output {
    pub fn new(req: Box<dyn Requester>) -> Output {
        Output { req, down: false }
    }

    /// Send what the output owns. All points go in one request; if the provider answers `ERR=` they are retried one by one and the
    /// rejected ones dropped. No answer leaves everything queued for the next cycle, with one log line per outage.
    pub fn process(&mut self, store: &Store, owner: usize) -> Vec<String> {
        let pending = store.pending(owner);
        if pending.is_empty() {
            return vec![];
        }
        let mut notes = vec![];
        match self.req.call(&request(&pending)) {
            Ok(r) if r.starts_with(b"ACK=") => self.settle(store, &pending, &[], ""),
            Ok(_) => self.retry(store, &pending, &mut notes),
            Err(_) => {
                store.no_reply(pending.iter().map(|p| p.0.as_str()));
                self.outage(&mut notes)
            }
        }
        notes
    }

    /// Ack every point of `pending` except those in `rejected` (`why` is the provider's reply for the ledger).
    fn settle(&mut self, store: &Store, pending: &[Pending], rejected: &[&str], why: &str) {
        self.down = false;
        for (tag, _, v) in pending {
            match rejected.contains(&tag.as_str()) {
                true => store.reject_why(tag, *v, why),
                false => store.ack(tag, *v),
            }
        }
    }

    fn retry(&mut self, store: &Store, pending: &[Pending], notes: &mut Vec<String>) {
        for p in pending {
            match self.req.call(&request(std::slice::from_ref(p))) {
                Ok(r) if r.starts_with(b"ACK=") => {
                    self.settle(store, std::slice::from_ref(p), &[], "")
                }
                Ok(r) => {
                    notes.push(format!(
                        "OutputModule: provider rejected {}",
                        crate::hint::show(&p.1)
                    ));
                    let why = String::from_utf8_lossy(&r);
                    let why = why.trim_end_matches('\0').trim_start_matches("ERR=");
                    self.settle(store, std::slice::from_ref(p), &[&p.0], why);
                }
                Err(_) => {
                    store.no_reply([p.0.as_str()]);
                    return self.outage(notes);
                }
            }
        }
    }

    fn outage(&mut self, notes: &mut Vec<String>) {
        if !self.down {
            notes.push("E: OutputModule: provider not responding".into());
        }
        self.down = true;
    }
}

/// One cycle; returns the log lines to print.
pub fn cycle(
    logic: &mut Logic,
    ladder: Option<&mut Ladder>,
    outputs: &mut [Output],
    store: &Store,
    cycle_ms: u64,
) -> Vec<String> {
    let mut notes = logic.scan(store, cycle_ms);
    if let Some(l) = ladder {
        l.scan(store);
    }
    for (i, out) in outputs.iter_mut().enumerate() {
        notes.extend(out.process(store, i));
    }
    store.cycle_done(outputs.iter().all(|o| !o.down));
    store.apply_internal();
    notes
}

/// Sleep `d`, waking early when `stop` is cancelled.
pub fn pause(d: Duration, stop: &CancellationToken) {
    let end = Instant::now() + d;
    while !stop.is_cancelled() && Instant::now() < end {
        std::thread::sleep(
            Duration::from_millis(50).min(end.saturating_duration_since(Instant::now())),
        );
    }
}

/// Take the program file's new content, between two cycles.
fn swap(ladder: Option<&mut Ladder>) {
    let Some(l) = ladder else {
        return;
    };
    match l.reload() {
        Ok(()) => {
            tracing::info!("ladder: the new program runs; variables, timers and counters kept")
        }
        Err(e) => {
            let e = e.replace('\n', " ");
            tracing::error!("ladder: new program refused, the old one runs on: {e}");
        }
    }
}

/// Run cycles every `cycle_ms` (plus the work) until `stop`.
pub fn run(
    mut logic: Logic,
    mut ladder: Option<Ladder>,
    mut outputs: Vec<Output>,
    store: Store,
    cycle_ms: u64,
    stop: CancellationToken,
    reload: Arc<AtomicBool>,
) {
    while !stop.is_cancelled() {
        if reload.swap(false, Ordering::Relaxed) {
            swap(ladder.as_mut());
        }
        for n in cycle(&mut logic, ladder.as_mut(), &mut outputs, &store, cycle_ms) {
            tracing::warn!("{n}");
        }
        pause(Duration::from_millis(cycle_ms), &stop);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fd::config::Opts;
    use crate::fd::ledger::State;
    use crate::fd::store::Layout;
    use crate::model::Kind;
    use std::collections::{HashMap, VecDeque};
    use std::sync::{Arc, Mutex};

    type Replies = VecDeque<Result<Vec<u8>, String>>;

    struct Script(Arc<Mutex<Replies>>, Arc<Mutex<Vec<String>>>);

    impl Requester for Script {
        fn call(&mut self, req: &[u8]) -> Result<Vec<u8>, String> {
            self.1
                .lock()
                .unwrap()
                .push(String::from_utf8_lossy(req).into_owned());
            self.0
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or(Err("no reply".into()))
        }
    }

    type Sent = Arc<Mutex<Vec<String>>>;

    fn output(replies: Replies) -> (Output, Arc<Mutex<Replies>>, Sent) {
        let (r, sent) = (Arc::new(Mutex::new(replies)), Sent::default());
        (
            Output::new(Box::new(Script(r.clone(), sent.clone()))),
            r,
            sent,
        )
    }

    fn ack() -> Result<Vec<u8>, String> {
        Ok(b"ACK=\0".to_vec())
    }

    fn err() -> Result<Vec<u8>, String> {
        Ok(b"ERR=no\0".to_vec())
    }

    fn timeout() -> Result<Vec<u8>, String> {
        Err("timeout".into())
    }

    /// External analog `ta` -> `p.a` and binary `tb` -> `p.b` (both owned by output 0), plus internal analog `n`.
    fn store() -> Store {
        Store::new(Layout {
            points: vec![
                ("p.a".into(), Kind::Analog, Some(0)),
                ("p.b".into(), Kind::Binary, Some(0)),
            ],
            external: vec![("ta".into(), "p.a".into()), ("tb".into(), "p.b".into())],
            internal: vec![("n".into(), Value::Analog(0.0))],
        })
    }

    fn queue_both(s: &Store) {
        s.write("ta", Value::Analog(1.5)).unwrap();
        s.write("tb", Value::Binary(true)).unwrap();
    }

    #[test]
    fn request_format() {
        let p = |t: &str, v| (t.to_string(), format!("p.{t}"), v);
        assert_eq!(
            request(&[p("a", Value::Analog(1.5)), p("b", Value::Binary(false))]),
            b"WRITE=p.a:1.500000,p.b:false\0"
        );
        assert_eq!(request(&[p("b", Value::Binary(true))]), b"WRITE=p.b:true\0");
    }

    #[test]
    fn items_print_like_c_printf() {
        assert_eq!(item("p", &Value::Analog(f64::NAN)), "p:nan");
        assert_eq!(item("p", &Value::Analog(f64::INFINITY)), "p:inf");
        assert_eq!(item("p", &Value::Analog(f64::NEG_INFINITY)), "p:-inf");
        assert_eq!(item("p", &Value::Analog(-0.0000004)), "p:-0.000000");
        assert_eq!(item("p", &Value::Binary(true)), "p:true");
    }

    #[test]
    fn an_ack_sets_the_points_and_clears_the_queue() {
        let (mut o, _, sent) = output([ack()].into());
        let s = store();
        queue_both(&s);
        assert!(o.process(&s, 0).is_empty());
        assert_eq!(*sent.lock().unwrap(), ["WRITE=p.b:true,p.a:1.500000\0"]);
        assert_eq!((s.get_f64("ta"), s.get_bool("tb")), (Some(1.5), Some(true)));
        assert!(!s.is_queued("ta") && !s.is_queued("tb"));
    }

    #[test]
    fn nothing_pending_or_not_mine_sends_nothing() {
        let (mut o, _, sent) = output([].into());
        let s = store();
        assert!(o.process(&s, 0).is_empty());
        queue_both(&s);
        assert!(o.process(&s, 1).is_empty()); // both points belong to output 0
        s.write("n", Value::Analog(1.0)).unwrap();
        assert!(sent.lock().unwrap().is_empty());
    }

    #[test]
    fn an_err_retries_per_point_and_drops_the_rejected() {
        let (mut o, _, sent) = output([err(), ack(), err()].into());
        let s = store();
        queue_both(&s);
        let notes = o.process(&s, 0);
        assert_eq!(notes, ["OutputModule: provider rejected p.a"]);
        assert_eq!(sent.lock().unwrap().len(), 3);
        assert_eq!(sent.lock().unwrap()[1], "WRITE=p.b:true\0");
        assert_eq!(
            (s.get_f64("ta"), s.get_bool("tb")),
            (Some(1.5), Some(true)),
            "the rejected value is applied all the same (ww-a7r)"
        );
        assert!(!s.is_queued("ta") && !s.is_queued("tb"));
    }

    #[test]
    fn no_reply_keeps_the_queue_and_logs_once_per_outage() {
        let (mut o, replies, _) = output([timeout(), timeout()].into());
        let s = store();
        queue_both(&s);
        assert_eq!(
            o.process(&s, 0),
            ["E: OutputModule: provider not responding"]
        );
        assert!(o.process(&s, 0).is_empty());
        assert!(s.is_queued("ta") && s.is_queued("tb"));
        assert_eq!(s.get_f64("ta"), Some(0.0));
        replies.lock().unwrap().extend([ack(), timeout()]);
        o.process(&s, 0); // back
        s.write("ta", Value::Analog(2.0)).unwrap();
        assert_eq!(
            o.process(&s, 0),
            ["E: OutputModule: provider not responding"]
        ); // a new outage
    }

    /// Spec 9.1: the real ACK, ERR (with its words) and no-reply paths set the ledger state.
    #[test]
    fn ledger_follows_ack_err_and_no_reply() {
        let state = |s: &Store| {
            s.log_since(0)
                .into_iter()
                .map(|e| (e.tag, e.state, e.reason))
                .collect::<Vec<_>>()
        };
        let put = |s: &Store| {
            s.write_via("ta", Value::Analog(1.5), "me", "tui").unwrap();
            s.write_via("tb", Value::Binary(true), "me", "tui").unwrap();
        };
        let (mut o, _, _) = output([ack()].into());
        let s = store();
        put(&s);
        o.process(&s, 0);
        assert!(state(&s).iter().all(|e| e.1 == State::Acked));
        // ERR for the batch, then per point: ta rejected with its text, tb acked
        let (mut o, _, _) = output([err(), ack(), err()].into());
        let s = store();
        put(&s);
        o.process(&s, 0);
        assert_eq!(
            state(&s),
            [
                ("ta".into(), State::Rejected, "no".into()),
                ("tb".into(), State::Acked, "".into())
            ]
        );
        // no reply to the batch
        let (mut o, _, _) = output([timeout()].into());
        let s = store();
        put(&s);
        o.process(&s, 0);
        assert!(state(&s).iter().all(|e| e.1 == State::NoReply));
        // no reply in the middle of the retries marks the point that got none (tb goes first)
        let (mut o, _, _) = output([err(), ack(), timeout()].into());
        let s = store();
        put(&s);
        o.process(&s, 0);
        assert_eq!(
            state(&s).iter().map(|e| e.1).collect::<Vec<_>>(),
            [State::NoReply, State::Acked]
        );
    }

    /// `STATUS` reads this: a cycle counts, and provider_ok follows whether the last request got a reply.
    #[test]
    fn a_cycle_records_cycles_and_provider_health() {
        let s = store();
        let (mut o, replies, _) = output([timeout(), ack()].into());
        let mut logic = Logic::parse("", &HashMap::new(), &Opts::default()).unwrap();
        let mut run = |o: &mut Output| cycle(&mut logic, None, std::slice::from_mut(o), &s, 100);
        s.write("ta", Value::Analog(1.0)).unwrap();
        run(&mut o);
        assert_eq!((s.health().cycles, s.health().provider_ok), (1, false));
        run(&mut o);
        assert_eq!((s.health().cycles, s.health().provider_ok), (2, true));
        assert!(replies.lock().unwrap().is_empty());
    }

    #[test]
    fn a_timeout_in_the_middle_of_the_retries_stops_them() {
        let (mut o, _, sent) = output([err(), timeout()].into());
        let s = store();
        queue_both(&s);
        assert_eq!(
            o.process(&s, 0),
            ["E: OutputModule: provider not responding"]
        );
        assert_eq!(sent.lock().unwrap().len(), 2);
        assert!(s.is_queued("ta") && s.is_queued("tb"));
    }

    #[test]
    fn a_cycle_runs_logic_then_outputs_then_local_writes() {
        let s = store();
        let kinds: HashMap<String, Kind> = [("ta", Kind::Analog), ("n", Kind::Analog)]
            .map(|(t, k)| (t.to_string(), k))
            .into();
        let mut logic = Logic::parse("ta = 4\nn = 6", &kinds, &Opts::default()).unwrap();
        let (o, _, sent) = output([ack()].into());
        let mut outs = [o];
        assert!(cycle(&mut logic, None, &mut outs, &s, 100).is_empty());
        assert_eq!(*sent.lock().unwrap(), ["WRITE=p.a:4.000000\0"]);
        assert_eq!((s.get_f64("ta"), s.get_f64("n")), (Some(4.0), Some(6.0)));
        assert_eq!(
            cycle(&mut logic, None, &mut outs, &s, 100),
            Vec::<String>::new()
        );
        assert_eq!(sent.lock().unwrap().len(), 1);
    }

    #[test]
    fn a_cycle_returns_logic_and_output_notes() {
        let s = store();
        let kinds: HashMap<String, Kind> = [("n".to_string(), Kind::Analog)].into();
        let mut logic = Logic::parse("n = 1 % 0", &kinds, &Opts::default()).unwrap();
        let (o, _, _) = output([timeout()].into());
        s.write("ta", Value::Analog(1.0)).unwrap();
        let notes = cycle(&mut logic, None, &mut [o], &s, 100);
        assert_eq!(notes.len(), 2);
        assert!(notes[0].starts_with("logic `n`"));
    }

    /// A ladder `x -> y` on external binary `tb` (read) and `ty` (written), `x` fed by the store.
    fn passthrough(dir: &str) -> Ladder {
        use crate::fd::config::{LadderSpec, Tags};
        use crate::fd::ladder::Backing;
        let prog = "vars: [{name: x, address: '%IX0.0', type: BOOL}, {name: y, address: '%QX0.0', type: BOOL}]\nrungs: [[{contact: x}, {coil: y}]]";
        let d = std::env::temp_dir().join(format!("ff-scan-{}-{dir}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("p.yaml"), prog).unwrap();
        let tags = Tags {
            kinds: [("tb", Kind::Binary), ("ty", Kind::Binary)]
                .map(|(t, k)| (t.to_string(), k))
                .into(),
            ..Tags::default()
        };
        let spec = LadderSpec {
            file: "p.yaml".into(),
            program: None,
            map: vec![("x".into(), "tb".into()), ("y".into(), "ty".into())],
        };
        Ladder::load(&spec, &d, &tags, &Backing::default(), &[], 100).unwrap()
    }

    fn ladder_store() -> Store {
        Store::new(Layout {
            points: vec![
                ("p.b".into(), Kind::Binary, Some(0)),
                ("p.y".into(), Kind::Binary, Some(0)),
            ],
            external: vec![("tb".into(), "p.b".into()), ("ty".into(), "p.y".into())],
            internal: vec![],
        })
    }

    #[test]
    fn a_cycle_steps_the_ladder_and_sends_its_output() {
        let s = ladder_store();
        let mut logic = Logic::parse("", &HashMap::new(), &Opts::default()).unwrap();
        let mut l = passthrough("cycle");
        let (o, _, sent) = output([ack()].into());
        let mut outs = [o];
        s.publish("p.b", 1.0, 1);
        assert!(cycle(&mut logic, Some(&mut l), &mut outs, &s, 100).is_empty());
        assert_eq!(*sent.lock().unwrap(), ["WRITE=p.y:true\0"]);
        assert_eq!(s.get_bool("ty"), Some(true));
        cycle(&mut logic, Some(&mut l), &mut outs, &s, 100);
        assert_eq!(sent.lock().unwrap().len(), 1, "unchanged: nothing re-sent");
    }

    #[test]
    fn the_first_scan_sends_a_q_tag_that_already_matches_once() {
        let s = ladder_store();
        let mut logic = Logic::parse("", &HashMap::new(), &Opts::default()).unwrap();
        let mut l = passthrough("first");
        let (o, _, sent) = output([ack(), ack()].into());
        let mut outs = [o];
        // `x` is false, so `y` is false: the tag already holds it, yet the provider must hear it
        cycle(&mut logic, Some(&mut l), &mut outs, &s, 100);
        assert_eq!(*sent.lock().unwrap(), ["WRITE=p.y:false\0"]);
        cycle(&mut logic, Some(&mut l), &mut outs, &s, 100);
        assert_eq!(sent.lock().unwrap().len(), 1, "only the first scan");
    }

    #[test]
    fn provider_down_keeps_ladder_writes_queued_and_the_ladder_scanning() {
        let s = ladder_store();
        let mut logic = Logic::parse("", &HashMap::new(), &Opts::default()).unwrap();
        let mut l = passthrough("down");
        let (o, replies, sent) = output([timeout(), timeout()].into());
        let mut outs = [o];
        s.publish("p.b", 1.0, 1);
        let n1 = cycle(&mut logic, Some(&mut l), &mut outs, &s, 100);
        assert_eq!(n1, ["E: OutputModule: provider not responding"]);
        assert!(s.is_queued("ty"));
        assert!(cycle(&mut logic, Some(&mut l), &mut outs, &s, 100).is_empty());
        assert_eq!(sent.lock().unwrap().len(), 2, "retried every cycle");
        // the ladder keeps scanning: the input falls and the queued value follows it
        s.publish("p.b", 0.0, 2);
        replies.lock().unwrap().push_back(ack());
        cycle(&mut logic, Some(&mut l), &mut outs, &s, 100);
        assert_eq!(sent.lock().unwrap()[2], "WRITE=p.y:false\0");
        assert!(!s.is_queued("ty"));
    }

    #[test]
    fn pause_waits_but_wakes_on_stop() {
        let stop = CancellationToken::new();
        let t = Instant::now();
        pause(Duration::from_millis(120), &stop);
        assert!(t.elapsed() >= Duration::from_millis(120));
        stop.cancel();
        let t = Instant::now();
        pause(Duration::from_secs(30), &stop);
        assert!(t.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn run_cycles_until_stopped() {
        let s = store();
        let kinds: HashMap<String, Kind> = [("n".to_string(), Kind::Analog)].into();
        let logic = Logic::parse("n = 3", &kinds, &Opts::default()).unwrap();
        let stop = CancellationToken::new();
        let (s2, stop2) = (s.clone(), stop.clone());
        let h =
            std::thread::spawn(move || run(logic, None, vec![], s2, 20, stop2, Default::default()));
        let t = Instant::now();
        while s.get_f64("n") != Some(3.0) && t.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
        stop.cancel();
        h.join().unwrap();
        assert_eq!(s.get_f64("n"), Some(3.0));
    }
}
