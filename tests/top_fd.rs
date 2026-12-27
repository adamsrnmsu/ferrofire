//! `ferrofire top --fd`: the read source against a fake control port (QUERY, then READ in chunks).

use crate::common::ports;
use ports::free_port;

use ferrofire::fd::config::{Config, Opts};
use ferrofire::fd::proto;
use ferrofire::top::{
    fd_cycle, fd_log, fd_query, fd_source, next_since, restarted, Kind, Kinds, LedgerRow, Msg,
    Table,
};
use ferrofire::transport::Requester;
use ferrofire::tui::{key, render, Action, App, Ctx, Prompt, Writer};
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use std::collections::VecDeque;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

/// A requester that records each request and answers from a script, one reply per call.
struct Fake {
    seen: Vec<String>,
    replies: VecDeque<Result<&'static str, &'static str>>,
}

fn fake(replies: &[Result<&'static str, &'static str>]) -> Fake {
    Fake {
        seen: vec![],
        replies: replies.iter().cloned().collect(),
    }
}

impl Requester for Fake {
    fn call(&mut self, req: &[u8]) -> Result<Vec<u8>, String> {
        self.seen.push(String::from_utf8_lossy(req).into());
        match self.replies.pop_front().unwrap_or(Err("script ended")) {
            Ok(r) => Ok(format!("{r}\0").into_bytes()),
            Err(e) => Err(e.into()),
        }
    }
}

fn tags(names: &[&str]) -> Vec<String> {
    names.iter().map(|s| s.to_string()).collect()
}

fn drain(rx: &std::sync::mpsc::Receiver<Msg>) -> Vec<String> {
    rx.try_iter()
        .filter(|m| !matches!(m, Msg::Kind(..)))
        .map(|m| match m {
            Msg::Tag { name, value, .. } => format!("{name}={value}"),
            Msg::Frame => "F".into(),
            Msg::Log(l) => l,
            Msg::Closed(c) => c,
            Msg::Kind(..) | Msg::Ledger(_) | Msg::WriteFailed(..) => "meta".into(),
        })
        .collect()
}

#[test]
fn read_reply_maps_to_tag_msgs() {
    let mut req = fake(&[Ok("ACK=a:1.500000,b:true,")]);
    let (tx, rx) = channel();
    fd_cycle(&mut req, &tags(&["a", "b"]), 2.0, &mut Kinds::new(), &tx).unwrap();
    assert_eq!(req.seen, ["READ=a,b"]);
    assert_eq!(drain(&rx), ["a=1.5", "b=1", "F"]);
}

#[test]
fn query_reply_builds_the_kind_map() {
    let mut req = fake(&[Ok("ACK=a,b,c,")]);
    assert_eq!(fd_query(&mut req).unwrap(), ["a", "b", "c"]);
    assert_eq!(req.seen, ["QUERY="]);
    let mut kinds = Kinds::new();
    let mut req = fake(&[Ok("ACK=a:1.5,b:false,")]);
    fd_cycle(&mut req, &tags(&["a", "b"]), 0.0, &mut kinds, &channel().0).unwrap();
    assert_eq!(kinds["a"], Kind::Analog);
    assert_eq!(kinds["b"], Kind::Binary);
    let mut dead = fake(&[Err("timeout"), Err("timeout")]);
    assert!(fd_query(&mut dead).unwrap_err().contains("timeout"));
    let mut none = fake(&[Ok("ERR=Client does not have any tag mappings")]);
    assert!(fd_query(&mut none).is_err());
}

#[test]
fn source_polls_in_chunks() {
    let names: Vec<String> = (0..250).map(|i| format!("t{i}")).collect();
    let mut req = fake(&[Ok("ACK=t0:1,"), Ok("ACK=t200:2,")]);
    let (tx, rx) = channel();
    fd_cycle(&mut req, &names, 0.0, &mut Kinds::new(), &tx).unwrap();
    assert_eq!(req.seen.len(), 2);
    assert!(req.seen[0].starts_with("READ=t0,t1,") && req.seen[1].starts_with("READ=t200,"));
    assert_eq!(drain(&rx), ["t0=1", "t200=2", "F"]);
}

#[test]
fn missing_tag_in_reply_is_skipped_not_fatal() {
    let mut req = fake(&[Ok("ACK=a:1,junk,c:x,b:3,")]);
    let (tx, rx) = channel();
    fd_cycle(
        &mut req,
        &tags(&["a", "b", "c"]),
        0.0,
        &mut Kinds::new(),
        &tx,
    )
    .unwrap();
    assert_eq!(drain(&rx), ["a=1", "b=3", "F"]);
}

#[test]
fn a_dead_port_is_an_error_and_sends_nothing() {
    let mut req = fake(&[Err("timeout"), Err("timeout")]);
    let (tx, rx) = channel();
    assert!(fd_cycle(&mut req, &tags(&["a"]), 0.0, &mut Kinds::new(), &tx).is_err());
    assert_eq!(drain(&rx), Vec::<String>::new());
}

// ---- write mode: the prompt state machine ----------------------------------------------------------------------

fn kinds() -> Kinds {
    [
        ("sp".to_string(), Kind::Analog),
        ("co".to_string(), Kind::Binary),
    ]
    .into()
}

fn press(
    mut p: Prompt,
    keys: &[KeyCode],
    sel: (&str, f64),
    undo: Option<&(String, f64, f64)>,
) -> (Prompt, Vec<Action>) {
    let kinds = kinds();
    let cx = Ctx {
        kinds: &kinds,
        selected: Some(sel),
        undo,
        by: "ann",
    };
    let mut acts = vec![];
    for k in keys {
        let (next, a) = key(p, *k, &cx);
        p = next;
        acts.extend(a);
    }
    (p, acts)
}

fn chars(s: &str) -> Vec<KeyCode> {
    s.chars().map(KeyCode::Char).collect()
}

fn send(request: &str, tag: &str, from: f64, to: f64) -> Action {
    Action::Send {
        request: request.into(),
        tag: tag.into(),
        from,
        to,
    }
}

#[test]
fn edit_confirm_send() {
    let mut ks = vec![KeyCode::Char('w')];
    ks.extend(chars("80"));
    ks.push(KeyCode::Enter);
    let (p, acts) = press(Prompt::Idle, &ks, ("sp", 60.0), None);
    assert_eq!(
        (p.clone(), acts),
        (
            Prompt::Confirming {
                tag: "sp".into(),
                from: 60.0,
                to: 80.0
            },
            vec![]
        )
    );
    let (p, acts) = press(p, &[KeyCode::Char('y')], ("sp", 60.0), None);
    assert_eq!(
        (p, acts),
        (
            Prompt::Idle,
            vec![send("VIA=tui;BY=ann;WRITE=sp:80", "sp", 60.0, 80.0)]
        )
    );
    // Backspace edits the text
    let (p, _) = press(
        Prompt::Idle,
        &[KeyCode::Char('w'), KeyCode::Char('9'), KeyCode::Backspace],
        ("sp", 1.0),
        None,
    );
    assert_eq!(
        p,
        Prompt::Editing {
            tag: "sp".into(),
            from: 1.0,
            text: String::new()
        }
    );
    // other keys while confirming change nothing
    let c = Prompt::Confirming {
        tag: "sp".into(),
        from: 1.0,
        to: 2.0,
    };
    assert_eq!(
        press(c.clone(), &[KeyCode::Char('x')], ("sp", 1.0), None),
        (c, vec![])
    );
}

#[test]
fn cancel_with_n_and_esc() {
    for cancel in [KeyCode::Char('n'), KeyCode::Esc] {
        let (p, acts) = press(
            Prompt::Idle,
            &[KeyCode::Char('w'), KeyCode::Enter, cancel],
            ("co", 0.0),
            None,
        );
        assert_eq!(
            (p, acts),
            (Prompt::Idle, vec![Action::Say("cancelled".into())]),
            "{cancel:?}"
        );
    }
    let (p, acts) = press(
        Prompt::Idle,
        &[KeyCode::Char('w'), KeyCode::Esc],
        ("co", 0.0),
        None,
    );
    assert_eq!(
        (p, acts),
        (Prompt::Idle, vec![Action::Say("cancelled".into())])
    );
}

#[test]
fn undo_writes_the_old_value_with_confirm() {
    let undo = ("sp".to_string(), 60.0, 80.0);
    let (p, acts) = press(
        Prompt::Idle,
        &[KeyCode::Char('u')],
        ("sp", 80.0),
        Some(&undo),
    );
    assert_eq!(
        (p.clone(), acts),
        (
            Prompt::Confirming {
                tag: "sp".into(),
                from: 80.0,
                to: 60.0
            },
            vec![]
        )
    );
    let (_, acts) = press(p, &[KeyCode::Char('y')], ("sp", 80.0), Some(&undo));
    assert_eq!(
        acts,
        vec![send("VIA=tui;BY=ann;WRITE=sp:60", "sp", 80.0, 60.0)]
    );
    let (p, acts) = press(Prompt::Idle, &[KeyCode::Char('u')], ("sp", 1.0), None);
    assert_eq!(
        (p, acts),
        (Prompt::Idle, vec![Action::Say("nothing to undo".into())])
    );
}

#[test]
fn binary_tag_toggles_on_enter() {
    let go = |from, text: &str| {
        let mut ks = vec![KeyCode::Char('w')];
        ks.extend(chars(text));
        ks.extend([KeyCode::Enter, KeyCode::Char('y')]);
        press(Prompt::Idle, &ks, ("co", from), None).1
    };
    assert_eq!(
        go(0.0, ""),
        vec![send("VIA=tui;BY=ann;WRITE=co:true", "co", 0.0, 1.0)]
    );
    assert_eq!(
        go(1.0, ""),
        vec![send("VIA=tui;BY=ann;WRITE=co:false", "co", 1.0, 0.0)]
    );
    assert_eq!(
        go(0.0, "on"),
        vec![send("VIA=tui;BY=ann;WRITE=co:true", "co", 0.0, 1.0)]
    );
    assert_eq!(
        go(1.0, "off"),
        vec![send("VIA=tui;BY=ann;WRITE=co:false", "co", 1.0, 0.0)]
    );
}

#[test]
fn analog_that_is_not_a_finite_number_is_refused_locally() {
    for text in ["inf", "NaN", "abc", "", "1,5"] {
        let mut ks = vec![KeyCode::Char('w')];
        ks.extend(chars(text));
        ks.push(KeyCode::Enter);
        let (p, acts) = press(Prompt::Idle, &ks, ("sp", 1.0), None);
        assert!(matches!(p, Prompt::Editing { .. }), "{text:?}: {p:?}");
        assert!(
            matches!(&acts[..], [Action::Say(m)] if m.contains("finite number")),
            "{text:?}: {acts:?}"
        );
    }
}

#[test]
fn kind_mismatch_is_refused_locally() {
    let try_it = |tag: &str, text: &str| {
        let mut ks = vec![KeyCode::Char('w')];
        ks.extend(chars(text));
        ks.push(KeyCode::Enter);
        press(Prompt::Idle, &ks, (tag, 1.0), None)
    };
    for (tag, text, word) in [("sp", "true", "not a switch"), ("co", "7", "is a switch")] {
        let (p, acts) = try_it(tag, text);
        assert!(matches!(p, Prompt::Editing { .. }));
        assert!(
            matches!(&acts[..], [Action::Say(m)] if m.contains(word)),
            "{tag} {text}: {acts:?}"
        );
    }
    // a tag with no value yet has no kind: the prompt does not open
    let (p, acts) = press(Prompt::Idle, &[KeyCode::Char('w')], ("zzz", 0.0), None);
    assert_eq!(
        (p, acts),
        (
            Prompt::Idle,
            vec![Action::Say("no value for zzz yet".into())]
        )
    );
}

// ---- write mode: the screen ------------------------------------------------------------------------------------

fn screen(a: &App, now: f64) -> Vec<String> {
    let mut term = Terminal::new(TestBackend::new(100, 20)).unwrap();
    term.draw(|f| render(f, a, now)).unwrap();
    let b = term.backend().buffer().clone();
    let w = usize::from(b.area.width);
    b.content()
        .chunks(w)
        .map(|r| r.iter().map(|c| c.symbol()).collect::<String>())
        .collect()
}

fn tag(name: &str, value: f64, at: f64) -> Msg {
    Msg::Tag {
        name: name.into(),
        value,
        at,
    }
}

fn row(seq: u64, tag: &str, state: &str, reason: &str) -> LedgerRow {
    LedgerRow {
        seq,
        tag: tag.into(),
        value: 1.0,
        state: state.into(),
        reason: reason.into(),
        by: "ann".into(),
        repeat: None,
    }
}

fn press_key(a: &mut App, c: KeyCode) {
    a.key(KeyEvent::new(c, KeyModifiers::NONE), 1.0);
}

fn app(write: bool) -> (App, std::sync::mpsc::Receiver<String>) {
    let (tx, rx) = channel();
    let mut a = App::new(Table::new(2.0), "fd".into(), String::new());
    if write {
        a = a.with_write(Writer {
            tx,
            by: "ann".into(),
        });
    }
    for (n, v) in [("co", 0.0), ("sp", 60.0), ("zz", 5.0)] {
        a.msg(tag(n, v, 0.0));
    }
    a.msg(Msg::Kind("co".into(), Kind::Binary));
    a.msg(Msg::Kind("sp".into(), Kind::Analog));
    (a, rx)
}

#[test]
fn w_on_replay_or_stream_says_read_only_source() {
    let (mut a, rx) = app(false);
    press_key(&mut a, KeyCode::Char('w'));
    assert!(
        screen(&a, 1.0)[19].contains("read-only source"),
        "{:?}",
        screen(&a, 1.0)[19]
    );
    for c in "wsy".chars() {
        press_key(&mut a, KeyCode::Char(c));
    }
    assert!(rx.try_recv().is_err());
    assert!(!screen(&a, 1.0)[0].contains("write"));
}

#[test]
fn keys_drive_a_write_through_the_screen() {
    let (mut a, rx) = app(true);
    press_key(&mut a, KeyCode::Down); // co -> sp
    for k in [KeyCode::Char('w'), KeyCode::Char('7'), KeyCode::Char('5')] {
        press_key(&mut a, k);
    }
    assert!(
        screen(&a, 1.0)[19].starts_with("write sp (number, now 60): 75_"),
        "{:?}",
        screen(&a, 1.0)[19]
    );
    press_key(&mut a, KeyCode::Enter);
    assert!(screen(&a, 1.0)[19].starts_with("write sp 60 -> 75 ? [y/N]  the device checks limits"));
    assert!(rx.try_recv().is_err(), "nothing is sent before y");
    press_key(&mut a, KeyCode::Char('y'));
    assert_eq!(rx.try_recv().unwrap(), "VIA=tui;BY=ann;WRITE=sp:75");
    assert!(screen(&a, 1.0)[19].starts_with("sent sp 75"));
    press_key(&mut a, KeyCode::Char('u'));
    press_key(&mut a, KeyCode::Char('y'));
    assert_eq!(rx.try_recv().unwrap(), "VIA=tui;BY=ann;WRITE=sp:60");
    press_key(&mut a, KeyCode::Char('u')); // the undo is itself undoable
    press_key(&mut a, KeyCode::Char('n'));
    assert!(rx.try_recv().is_err());
}

#[test]
fn no_write_flag_sends_nothing() {
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let (tx, rx) = channel();
    fd_source(
        Box::new(Rec(seen.clone())),
        vec!["a".into()],
        Instant::now(),
        tx,
        None,
    );
    std::thread::sleep(Duration::from_millis(600));
    let sent = seen.lock().unwrap().clone();
    assert!(
        sent.len() >= 2 && sent.iter().all(|r| r == "READ=a"),
        "{sent:?}"
    );
    assert!(rx.try_iter().any(|m| matches!(m, Msg::Tag { .. })));
}

/// A control port that answers READ and records every request.
struct Rec(Arc<Mutex<Vec<String>>>);

impl Requester for Rec {
    fn call(&mut self, req: &[u8]) -> Result<Vec<u8>, String> {
        let r = String::from_utf8_lossy(req).to_string();
        self.0.lock().unwrap().push(r.clone());
        Ok(match r.split_once('=').map(|p| p.0) {
            Some("LOG") => b"ACK=[]\0".to_vec(),
            _ => b"ACK=a:1.000000,\0".to_vec(),
        })
    }
}

#[test]
fn ledger_markers_follow_log_states() {
    let (mut a, _rx) = app(true);
    let marker = |a: &App| {
        screen(a, 1.0)
            .iter()
            .find(|l| l.starts_with("sp "))
            .unwrap()
            .trim_end()
            .to_string()
    };
    assert!(
        marker(&a).ends_with("good") || marker(&a).contains("STALE") || marker(&a).contains("good")
    );
    for (state, want) in [
        ("queued", ".."),
        ("acked", "ok"),
        ("rejected", "!!"),
        ("no_reply", "??"),
    ] {
        a.msg(Msg::Ledger(vec![row(1, "sp", state, "")]));
        assert!(marker(&a).ends_with(want), "{state}: {}", marker(&a));
    }
    // the newest write of a tag decides; other tags stay unmarked
    a.msg(Msg::Ledger(vec![row(2, "sp", "queued", "")]));
    assert!(marker(&a).ends_with(".."));
    let zz = screen(&a, 1.0)
        .into_iter()
        .find(|l| l.starts_with("zz "))
        .unwrap();
    assert!(!zz.contains("..") && !zz.contains("ok"));
    // the reason of a rejected write shows in the history pane
    a.msg(Msg::Ledger(vec![row(3, "co", "rejected", "nope")]));
    press_key(&mut a, KeyCode::Char('e'));
    let pane = screen(&a, 1.0).join("\n");
    assert!(
        pane.contains("history") && pane.contains("#3 ann co=1 rejected (nope)"),
        "{pane}"
    );
}

#[test]
fn effect_line_when_provider_value_moves() {
    let (mut a, _rx) = app(true);
    a.msg(Msg::Ledger(vec![row(1, "sp", "queued", "")]));
    a.msg(tag("zz", 6.0, 1.0)); // not acked yet: nothing is watched
    a.msg(Msg::Ledger(vec![row(1, "sp", "acked", "")]));
    a.msg(tag("sp", 75.0, 2.0)); // the written tag itself is no effect
    a.msg(tag("zz", 7.5, 3.0));
    a.msg(tag("zz", 9.0, 4.0)); // one line for each tag
    a.msg(tag("co", 0.0, 4.0)); // did not move
    a.msg(Msg::Ledger(vec![row(1, "sp", "acked", "")])); // the same ack again starts no new watch
    a.msg(tag("zz", 12.0, 5.0));
    press_key(&mut a, KeyCode::Char('e'));
    let pane = screen(&a, 5.0).join("\n");
    assert_eq!(pane.matches("zz 6 -> 7.5").count(), 1, "{pane}");
    assert!(
        !pane.contains("sp 60") && !pane.contains("co 0 ->") && !pane.contains("-> 9"),
        "{pane}"
    );
    // after the 10 s window nothing is added
    a.msg(tag("zz", 99.0, 40.0));
    assert!(!screen(&a, 40.0).join("\n").contains("-> 99"));
}

#[test]
fn a_repeated_command_is_one_history_line_and_is_watched_once_at_a_time() {
    let (mut a, _rx) = app(true);
    let rep = |seq, name: &str, n| LedgerRow {
        repeat: Some((2, n)),
        ..row(seq, name, "acked", "local")
    };
    a.msg(Msg::Ledger(vec![row(1, "sp", "acked", "")]));
    a.msg(Msg::Ledger(vec![rep(2, "co", 1)]));
    a.msg(tag("zz", 7.0, 2.0));
    a.msg(Msg::Ledger(vec![rep(5, "co", 4)])); // its watch still runs
    a.msg(tag("zz", 9.0, 3.0));
    press_key(&mut a, KeyCode::Char('e'));
    let pane = screen(&a, 3.0).join("\n");
    assert!(pane.contains("#1 ann sp=1 acked"), "{pane}");
    assert!(pane.contains("#5 ann co=1 acked (local) repeat 4"));
    assert!(
        !pane.contains("#2 ") && !pane.contains("zz 7 -> 9"),
        "{pane}"
    );
    // a repeat after that window is watched again
    a.msg(tag("zz", 9.0, 40.0));
    a.msg(Msg::Ledger(vec![rep(6, "co", 5)]));
    a.msg(tag("zz", 11.0, 41.0));
    assert!(screen(&a, 41.0).join("\n").contains("zz 9 -> 11"));
}

#[test]
fn repeats_of_many_tags_leave_the_real_writes_in_the_history() {
    let (mut a, _rx) = app(true);
    a.msg(Msg::Ledger(vec![row(1, "sp", "acked", "")]));
    let rep = |seq| LedgerRow {
        repeat: Some((seq, 1)),
        ..row(seq, "co", "acked", "local")
    };
    a.msg(Msg::Ledger((2..500).map(rep).collect()));
    assert_eq!(a.writes_kept(), 65);
}

#[test]
fn log_replies_parse_and_the_next_poll_starts_below_the_oldest_queued() {
    let mut req = fake(&[Ok(
        r#"ACK=[{"seq":4,"t_ms":1,"by":"ann","via":"tui","tag":"co","value":true,"state":"acked","reason":null},{"seq":5,"by":"x","tag":"sp","value":2.5,"state":"rejected","reason":"nope","first":2,"count":3},{"tag":"bad"}]"#,
    )]);
    let rows = fd_log(&mut req, 3).unwrap();
    assert_eq!(req.seen, ["LOG=3"]);
    assert_eq!(rows.len(), 2, "an entry with no seq is skipped");
    assert_eq!(
        (rows[0].value, rows[0].state.as_str(), rows[0].by.as_str()),
        (1.0, "acked", "ann")
    );
    assert_eq!((rows[0].repeat, rows[1].repeat), (None, Some((2, 3))));
    assert_eq!((rows[1].value, rows[1].reason.as_str()), (2.5, "nope"));
    assert!(fd_log(&mut fake(&[Ok("ACK=oops")]), 0).is_err());
    assert!(fd_log(&mut fake(&[Ok("ERR=x")]), 0).is_err());
    // all done: after the newest; one still queued: just under it, so its next state is seen
    assert_eq!(next_since(0, &rows), 5);
    assert_eq!(next_since(9, &rows), 9);
    let mixed = [
        row(4, "a", "queued", ""),
        row(5, "b", "acked", ""),
        row(6, "c", "queued", ""),
    ];
    assert_eq!(next_since(0, &mixed), 3);
    assert_eq!(next_since(7, &[]), 7);
}

// ---- end to end: a real device with a control port, a fake provider ----------------------------------------------

fn device(prov: u16) -> String {
    format!(
        "<SCEPTRE><field-device><name>d</name><cycle-time>20</cycle-time>\
        <tags><external-tag><name>co</name><io>O0</io><type>binary</type></external-tag>\
        <external-tag><name>sp</name><io>O1</io><type>analog</type></external-tag></tags>\
        <output><endpoint>tcp://127.0.0.1:{prov}</endpoint><binary><id>O0</id><name>p.co</name></binary>\
        <analog><id>O1</id><name>p.sp</name></analog></output>\
        </field-device></SCEPTRE>"
    )
}

#[test]
fn a_key_sequence_writes_through_a_real_control_port_to_the_provider() {
    let (prov, ctl) = (free_port(), free_port());
    let stop = CancellationToken::new();
    let rep = zmq::Context::new().socket(zmq::REP).unwrap();
    rep.set_rcvtimeo(50).unwrap();
    rep.bind(&format!("tcp://127.0.0.1:{prov}")).unwrap();
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let provider = std::thread::spawn({
        let (stop, seen) = (stop.clone(), seen.clone());
        move || {
            while !stop.is_cancelled() {
                if let Ok(b) = rep.recv_bytes(0) {
                    seen.lock().unwrap().push(
                        String::from_utf8_lossy(&b)
                            .trim_end_matches('\0')
                            .to_string(),
                    );
                    rep.send("ACK=\0", 0).unwrap();
                }
            }
        }
    });
    let mut cfg = Config::parse(&device(prov), proto::REGISTRY, &Opts::default()).unwrap();
    let ep = format!("tcp://127.0.0.1:{ctl}");
    cfg.control = Some(ep.clone());
    let dev = std::thread::spawn({
        let stop = stop.clone();
        move || ferrofire::fd::run(cfg, stop, false).unwrap()
    });
    let mut req = ferrofire::transport::requester(&ep, 1000).unwrap();
    let t = Instant::now();
    let tags = loop {
        match fd_query(&mut *req) {
            Ok(t) => break t,
            Err(e) => assert!(
                t.elapsed() < Duration::from_secs(10),
                "no control port: {e}"
            ),
        }
    };
    assert_eq!(tags, ["co", "sp"]);
    let (tx, rx) = channel();
    let (wtx, wrx) = channel();
    fd_source(req, tags, Instant::now(), tx, Some(wrx));
    let mut a = App::new(Table::new(2.0), "fd".into(), String::new()).with_write(Writer {
        tx: wtx,
        by: "ann".into(),
    });
    let pump = |a: &mut App, until: &dyn Fn(&App) -> bool| {
        let t = Instant::now();
        while !until(a) {
            assert!(
                t.elapsed() < Duration::from_secs(10),
                "{:?}",
                screen(a, 1.0)
            );
            rx.try_iter().for_each(|m| a.msg(m));
            std::thread::sleep(Duration::from_millis(30));
        }
    };
    let has = |s: &str| {
        let s = s.to_string();
        move |a: &App| {
            screen(a, 1.0)
                .iter()
                .any(|l| l.starts_with(&s) && l.contains("good"))
        }
    };
    pump(&mut a, &|a| has("co")(a) && has("sp")(a));
    // the first row is co, a switch: w, Enter (toggle), y
    for k in [KeyCode::Char('w'), KeyCode::Enter, KeyCode::Char('y')] {
        press_key(&mut a, k);
    }
    pump(&mut a, &|a| {
        screen(a, 1.0)
            .iter()
            .any(|l| l.starts_with("co ") && l.trim_end().ends_with("ok"))
    });
    let sent = seen.lock().unwrap().join(" ");
    assert!(sent.contains("WRITE=p.co:true"), "{sent}");
    stop.cancel();
    provider.join().unwrap();
    dev.join().unwrap();
}

#[test]
fn the_selected_row_is_highlighted_only_in_write_mode() {
    use ratatui::style::Modifier;
    let reversed = |a: &App| -> Vec<bool> {
        let mut term = Terminal::new(TestBackend::new(100, 20)).unwrap();
        term.draw(|f| render(f, a, 1.0)).unwrap();
        let b = term.backend().buffer().clone();
        (2..5)
            .map(|y| {
                b.cell((0, y))
                    .unwrap()
                    .modifier
                    .contains(Modifier::REVERSED)
            })
            .collect()
    };
    let (mut a, _rx) = app(true);
    assert_eq!(reversed(&a), [true, false, false]);
    press_key(&mut a, KeyCode::Down);
    assert_eq!(reversed(&a), [false, true, false]);
    for _ in 0..5 {
        press_key(&mut a, KeyCode::Char('j')); // stops at the last row
    }
    assert_eq!(reversed(&a), [false, false, true]);
    press_key(&mut a, KeyCode::Up);
    press_key(&mut a, KeyCode::Char('k'));
    press_key(&mut a, KeyCode::Char('k')); // stops at the first row
    assert_eq!(reversed(&a), [true, false, false]);
    assert_eq!(reversed(&app(false).0), [false, false, false]);
    // a filter that hides the selected row leaves the cursor on the last row that shows
    press_key(&mut a, KeyCode::Down);
    press_key(&mut a, KeyCode::Down);
    for k in [
        KeyCode::Char('/'),
        KeyCode::Char('c'),
        KeyCode::Char('o'),
        KeyCode::Enter,
    ] {
        press_key(&mut a, k);
    }
    assert!(reversed(&a)[0]);
}

#[test]
fn the_help_line_follows_the_filter_and_the_history_toggle() {
    let (mut a, _rx) = app(true);
    assert!(screen(&a, 1.0)[19].starts_with("q quit"));
    press_key(&mut a, KeyCode::Char('/'));
    assert!(screen(&a, 1.0)[19].starts_with("filter: type"));
    press_key(&mut a, KeyCode::Esc);
    assert!(screen(&a, 1.0)[19].starts_with("q quit"));
    assert!(screen(&a, 1.0)[11].contains("log (>="));
    press_key(&mut a, KeyCode::Char('e'));
    assert!(screen(&a, 1.0)[11].contains("history") && !screen(&a, 1.0)[11].contains("log (>="));
    press_key(&mut a, KeyCode::Char('e'));
    assert!(screen(&a, 1.0)[11].contains("log (>="));
}

#[test]
fn a_lower_uptime_means_the_device_restarted() {
    assert!(restarted(5_000, Some(100)));
    assert!(!restarted(5_000, Some(5_000)), "same uptime: not a restart");
    assert!(!restarted(5_000, Some(6_000)));
    assert!(
        !restarted(5_000, None),
        "a device with no STATUS never restarts"
    );
}

// ---- failed writes, and values that moved since the prompt opened ------------------------------------------------

/// A control port whose answer to a write is an error.
struct WriteFails;

impl Requester for WriteFails {
    fn call(&mut self, req: &[u8]) -> Result<Vec<u8>, String> {
        let r = String::from_utf8_lossy(req);
        match r.split_once('=').map(|p| p.0) {
            _ if r.contains("WRITE=") => Err("timed out".into()),
            Some("LOG") => Ok(b"ACK=[]\0".to_vec()),
            _ => Ok(b"ACK=sp:1.000000,\0".to_vec()),
        }
    }
}

#[test]
fn a_write_that_fails_comes_back_as_a_message_with_its_tag() {
    let (wtx, wrx) = channel();
    let (tx, rx) = channel();
    fd_source(
        Box::new(WriteFails),
        vec!["sp".into()],
        Instant::now(),
        tx,
        Some(wrx),
    );
    wtx.send("VIA=tui;BY=ann;WRITE=sp:75".into()).unwrap();
    let end = Instant::now() + Duration::from_secs(5);
    let failed = rx
        .iter()
        .take_while(|_| Instant::now() < end)
        .find_map(|m| match m {
            Msg::WriteFailed(i, t, e) => Some((i, t, e)),
            _ => None,
        })
        .expect("a WriteFailed message");
    assert_eq!(failed, (1, "sp".to_string(), "timed out".to_string()));
}

fn type_value(a: &mut App, value: &str) {
    press_key(a, KeyCode::Char('w'));
    for c in value.chars() {
        press_key(a, KeyCode::Char(c));
    }
    press_key(a, KeyCode::Enter);
}

#[test]
fn a_failed_write_is_said_on_the_status_line_and_undo_skips_it() {
    let (mut a, rx) = app(true);
    press_key(&mut a, KeyCode::Down);
    type_value(&mut a, "75");
    press_key(&mut a, KeyCode::Char('y'));
    type_value(&mut a, "80");
    press_key(&mut a, KeyCode::Char('y'));
    assert_eq!(rx.try_iter().count(), 2);
    a.msg(Msg::WriteFailed(2, "sp".into(), "timed out".into()));
    assert!(
        screen(&a, 1.0)[19].starts_with("write failed: sp: timed out"),
        "{:?}",
        screen(&a, 1.0)[19]
    );
    // undo goes back to the write before the failed one: 75 -> 60 (the value now is 60)
    press_key(&mut a, KeyCode::Char('u'));
    assert!(
        screen(&a, 1.0)[19].starts_with("write sp 75 -> 60 ? [y/N]"),
        "{:?}",
        screen(&a, 1.0)[19]
    );
}

#[test]
fn a_failure_of_another_tag_keeps_the_undo_and_one_failed_write_leaves_nothing_to_undo() {
    let (mut a, _rx) = app(true);
    press_key(&mut a, KeyCode::Down);
    type_value(&mut a, "75");
    press_key(&mut a, KeyCode::Char('y'));
    a.msg(Msg::WriteFailed(9, "zz".into(), "x".into()));
    press_key(&mut a, KeyCode::Char('u'));
    assert!(screen(&a, 1.0)[19].starts_with("write sp 75 -> 60 ? [y/N]"));
    press_key(&mut a, KeyCode::Char('n'));
    a.msg(Msg::WriteFailed(1, "sp".into(), "x".into()));
    press_key(&mut a, KeyCode::Char('u'));
    assert!(
        screen(&a, 1.0)[19].starts_with("nothing to undo"),
        "{:?}",
        screen(&a, 1.0)[19]
    );
}

#[test]
fn a_late_failure_of_an_older_write_keeps_the_undo_of_the_newer_one() {
    let (mut a, _rx) = app(true);
    press_key(&mut a, KeyCode::Down);
    type_value(&mut a, "75");
    press_key(&mut a, KeyCode::Char('y'));
    type_value(&mut a, "80");
    press_key(&mut a, KeyCode::Char('y'));
    a.msg(Msg::WriteFailed(1, "sp".into(), "timed out".into()));
    press_key(&mut a, KeyCode::Char('u'));
    assert!(
        screen(&a, 1.0)[19].starts_with("write sp 80 -> 60 ? [y/N]"),
        "{:?}",
        screen(&a, 1.0)[19]
    );
}

#[test]
fn a_toggle_whose_value_moved_since_w_is_not_sent() {
    let (mut a, rx) = app(true);
    press_key(&mut a, KeyCode::Char('w'));
    press_key(&mut a, KeyCode::Enter); // co is 0, so the toggle writes 1
    assert!(screen(&a, 1.0)[19].starts_with("write co 0 -> 1 ? [y/N]"));
    a.msg(tag("co", 1.0, 1.0)); // somebody else switched it on
    press_key(&mut a, KeyCode::Char('y'));
    assert!(rx.try_recv().is_err(), "the stale toggle is not sent");
    assert!(
        screen(&a, 1.0)[19].starts_with("co reads 1, not 0: wait for the device, then start again"),
        "{:?}",
        screen(&a, 1.0)[19]
    );
}

#[test]
fn undo_restores_the_live_value_not_the_one_seen_when_the_prompt_opened() {
    let (mut a, rx) = app(true);
    press_key(&mut a, KeyCode::Down);
    press_key(&mut a, KeyCode::Char('w'));
    for c in "75".chars() {
        press_key(&mut a, KeyCode::Char(c));
    }
    press_key(&mut a, KeyCode::Enter);
    a.msg(tag("sp", 62.0, 1.0)); // a number moves all the time, so it is still sent
    press_key(&mut a, KeyCode::Char('y'));
    assert_eq!(rx.try_recv().unwrap(), "VIA=tui;BY=ann;WRITE=sp:75");
    press_key(&mut a, KeyCode::Char('u'));
    press_key(&mut a, KeyCode::Char('y'));
    assert_eq!(rx.try_recv().unwrap(), "VIA=tui;BY=ann;WRITE=sp:62");
}

#[test]
fn a_toggle_that_did_not_move_is_sent_while_paused_or_not() {
    let (mut a, rx) = app(true);
    press_key(&mut a, KeyCode::Char('p'));
    press_key(&mut a, KeyCode::Char('w'));
    press_key(&mut a, KeyCode::Enter);
    press_key(&mut a, KeyCode::Char('y'));
    assert_eq!(rx.try_recv().unwrap(), "VIA=tui;BY=ann;WRITE=co:true");
}
