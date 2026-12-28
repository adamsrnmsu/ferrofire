//! `ferrofire rewind`: put a running plant, and the field devices that work with it, back a number of seconds
//! (docs/tools.md "Rewind"). The provider (`run --rewind`) and each device (`<control rewind="true"/>`) keep one checkpoint per
//! plant second. The order matters: the plant is held, the devices go back, then the plant, and only then does it run on. A
//! device that is back waits for the plant, so it never answers the plant of before the rewind.
//!
//! The provider side is a talk on the control socket of `ferrofire log`, which is local to the host: `rewind <seconds>`, a
//! reply, `go`, a reply. The plant is held between the two replies, and a client that goes away lets it run on.

use crate::bennu::Shared;
use crate::breakpoint::{self, Breaker};
use crate::hint::lock;
use crate::model::{Model, BACK};
use crate::transport::Requester;
use serde_json::Value as Json;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};

/// The longest a plant is held for a client, and a device waits for the plant to go back.
pub const HOLD: Duration = Duration::from_secs(60);
/// How long a field device may take to answer: it answers between two scan cycles, and a cycle can wait 5 s for the provider.
const DEVICE_MS: i32 = 10_000;

// ---- plant time on the wire ----------------------------------------------------------------------------------

/// The plant time of a snapshot in seconds (`_ff.pt`), and how many times the provider had gone back before it (`_ff.back`).
/// The time alone does not show a rewind: when the plant publishes seldom, it can be the same before and after one.
pub type PlantTime = (f64, u64);

static PLANT_TIME: Mutex<Option<PlantTime>> = Mutex::new(None);
static WENT_BACK: AtomicU64 = AtomicU64::new(0);

/// The engine of a provider that can go back, just before it publishes a snapshot of plant time `t`.
pub fn set_plant_time(t: f64) {
    *lock(&PLANT_TIME) = Some((t, WENT_BACK.load(Ordering::Relaxed)));
}

/// What the datagrams carry; `None` in every process but a provider that can go back.
pub fn plant_time() -> Option<PlantTime> {
    *lock(&PLANT_TIME)
}

// ---- the engine's side ---------------------------------------------------------------------------------------

enum Ask {
    Hold(u32),
    Go,
    Release,
}

pub(crate) type Reply = Result<String, String>;

/// What the control socket asks of the engine, and where the answer goes.
enum Call {
    Rewind(Ask, mpsc::Sender<Reply>),
    Break(breakpoint::Ask, mpsc::Sender<Reply>),
}

/// How the control socket reaches the engine of this process, or why it cannot.
static ENGINE: Mutex<Result<mpsc::Sender<Call>, &str>> =
    Mutex::new(Err("only `ferrofire run` has a plant to stop or put back"));

/// This process has an engine whose plant cannot be stopped or put back.
pub fn no_desk(why: &'static str) {
    *lock(&ENGINE) = Err(why);
}

/// What the engine does this tick.
#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Turn {
    Run,
    /// Publish the last snapshot again; do not step.
    Held,
    /// `ferrofire break` stopped the plant: publish the REP copy of the snapshot; do not step.
    Stopped,
    /// The model was just put back: run.
    Back,
}

/// Where the engine takes the calls of the control socket, between two ticks.
pub struct Desk {
    calls: mpsc::Receiver<Call>,
    /// The checkpoint a held plant will go back to.
    to: Option<f64>,
    breaker: Breaker,
}

/// The desk of this process's engine.
pub fn desk() -> Desk {
    let (tx, calls) = mpsc::channel();
    *lock(&ENGINE) = Ok(tx);
    Desk {
        calls,
        to: None,
        breaker: Breaker::default(),
    }
}

impl Desk {
    pub fn turn(&mut self, model: &mut Model, sh: &Mutex<Shared>) -> Turn {
        let mut back = false;
        while let Ok(call) = self.calls.try_recv() {
            let (ask, reply) = match call {
                Call::Rewind(ask, reply) => (ask, reply),
                Call::Break(ask, reply) => {
                    self.breaker.take(ask, reply, model, sh);
                    continue;
                }
            };
            let went = matches!(ask, Ask::Go);
            let done = self.serve(ask, model, sh);
            back |= went && done.is_ok();
            if reply.send(done).is_err() {
                self.to = None; // nobody is there to let go of the plant
            }
        }
        match self.to {
            Some(_) => Turn::Held,
            None if back => Turn::Back,
            None => self.breaker.turn(sh),
        }
    }

    /// After each tick that stepped the model.
    pub fn ran(&mut self, model: &mut Model, sh: &Mutex<Shared>) {
        self.breaker.ran(model, sh);
    }

    fn serve(&mut self, ask: Ask, model: &mut Model, sh: &Mutex<Shared>) -> Reply {
        match ask {
            Ask::Hold(_) if self.to.is_some() => Err("another rewind is running".into()),
            Ask::Hold(seconds) => {
                let (now, to) = model.look_back(seconds)?;
                self.to = Some(to);
                Ok(format!("{now:.3}\t{to:.3}"))
            }
            Ask::Go => {
                let to = self.to.take().ok_or("the plant is not held")?;
                model.back_to(to)?;
                WENT_BACK.fetch_add(1, Ordering::Relaxed);
                // what came in since is an answer to a plant that is no more
                let dropped = std::mem::take(&mut lock(sh).queue).len();
                Ok(format!("{to:.3}\t{dropped}"))
            }
            Ask::Release => {
                self.to = None;
                Ok(String::new())
            }
        }
    }
}

// ---- the control socket's side -------------------------------------------------------------------------------

fn ask(a: Ask) -> Reply {
    call(|tx| Call::Rewind(a, tx))
}

pub(crate) fn ask_break(a: breakpoint::Ask) -> Reply {
    call(|tx| Call::Break(a, tx))
}

fn call(with: impl FnOnce(mpsc::Sender<Reply>) -> Call) -> Reply {
    let (tx, rx) = mpsc::channel();
    let engine = lock(&ENGINE).clone()?;
    let gone = "the engine has stopped";
    engine.send(with(tx)).map_err(|_| gone)?;
    rx.recv().map_err(|_| gone)?
}

pub(crate) fn say(mut s: &UnixStream, r: &Reply) -> bool {
    let line = match r {
        Ok(text) => format!("ok\t{text}\n"),
        Err(e) => format!("error: {e}\n"),
    };
    s.write_all(line.as_bytes()).is_ok()
}

/// One rewind on the control socket, from the seconds of its first line on. The plant runs on when the client goes away,
/// says anything but `go`, or says nothing for `HOLD`.
pub fn talk(s: &UnixStream, seconds: &str) {
    let _ = s.set_read_timeout(Some(HOLD));
    let n = seconds.trim().parse().ok();
    let n = n.filter(|n| (1..=BACK).contains(n));
    let held = match n {
        Some(n) => ask(Ask::Hold(n)),
        None => Err(format!("rewind takes 1 to {BACK} seconds")),
    };
    if held.is_err() {
        say(s, &held);
        return;
    }
    let mut line = String::new();
    let go = say(s, &held) && BufReader::new(s).read_line(&mut line).is_ok() && line == "go\n";
    if go {
        say(s, &ask(Ask::Go));
    } else {
        let _ = ask(Ask::Release);
    }
}

// ---- `ferrofire rewind` --------------------------------------------------------------------------------------

const USAGE: &str =
    "ferrofire rewind SECONDS [--pid N | --name NAME] [--fd tcp://RTU:1340]... (on the provider's host)";

/// Put the plant of a running provider, and field devices, back a number of seconds
#[derive(Debug, clap::Parser)]
#[command(name = "ferrofire rewind")]
pub struct Cli {
    /// How far to go back in plant time, 1 to 600
    #[arg(value_name = "SECONDS", value_parser = clap::value_parser!(u32).range(1..=i64::from(BACK)))]
    seconds: u32,
    /// Process id of the provider, when several run on this host
    #[arg(long, value_name = "N")]
    pid: Option<u32>,
    /// Name of the provider's control socket
    #[arg(long, default_value = "run")]
    name: String,
    /// Control port of a field device to put back too, repeatable. Name every device that writes to the plant: one that is left out sends its newer commands again
    #[arg(long = "fd", value_name = "ENDPOINT")]
    fd: Vec<String>,
}

pub fn main(cli: Cli) {
    crate::bennu::exit_on_err("rewind", USAGE, run(&cli));
}

fn run(a: &Cli) -> Result<(), String> {
    let sock = crate::log::pick(&crate::log::run_dirs(), a.pid, Some(&a.name))?;
    let dial = |ep: &String| Ok((ep.clone(), crate::transport::requester(ep, DEVICE_MS)?));
    let mut rtus = a.fd.iter().map(dial).collect::<Result<Vec<_>, String>>()?;
    rewind(&sock, a.seconds, &mut rtus, &mut |line| println!("{line}"))?;
    all_hear(&mut rtus, Instant::now() + HOLD / 2)
}

/// A field device's control port: its endpoint, and the way to it.
type Rtu = (String, Box<dyn Requester>);

/// The whole rewind. A device that fails after `hold` is an error, but the others and the plant are put back all the same.
fn rewind(
    sock: &Path,
    seconds: u32,
    rtus: &mut [Rtu],
    say: &mut dyn FnMut(String),
) -> Result<(), String> {
    let plant = hold(sock, seconds, rtus).map_err(|e| format!("{e}\nnothing was put back"))?;
    say(format!("plant: held at {:.3} s", plant.now));
    let mut failed = vec![];
    for (ep, req) in rtus.iter_mut() {
        match command(&mut **req, &format!("REWIND={:.3}", plant.to)) {
            Ok(at) => say(format!("{ep}: back at {at} s")),
            Err(e) => failed.push(format!("{ep}: NOT put back: {e}")),
        }
    }
    match plant.go() {
        Ok((at, dropped)) => say(format!(
            "plant: back at {at} s, {dropped} waiting writes dropped"
        )),
        Err(e) => failed.push(format!("plant: NOT put back: {e}")),
    }
    none(failed)
}

/// Hold the plant once every device said that it can go where the plant will go.
fn hold(sock: &Path, seconds: u32, rtus: &mut [Rtu]) -> Result<Plant, String> {
    let kept = rtus.iter_mut().map(kept).collect::<Result<Vec<_>, _>>()?;
    let plant = Plant::hold(sock, seconds).map_err(|e| format!("plant: {e}"))?;
    for ((ep, _), span) in rtus.iter().zip(kept) {
        reaches(span, plant.to).map_err(|e| format!("{ep}: {e}"))?;
    }
    Ok(plant)
}

/// One request to a control port; the text after `ACK=`. It goes to the terminal, so it holds no control characters (JSON, which
/// some answers are, has them only between its tokens).
pub(crate) fn command(req: &mut dyn Requester, line: &str) -> Reply {
    let r = req.call(format!("{line}\0").as_bytes())?;
    let r = String::from_utf8_lossy(&r);
    let r = r.trim_end_matches('\0').replace(char::is_control, " ");
    match r.strip_prefix("ACK=") {
        Some(text) => Ok(text.into()),
        None => Err(r.trim_start_matches("ERR=").into()),
    }
}

/// Wait until every device heard that the plant is back too. One that does not hear it stands still, and only its log would say so.
fn all_hear(rtus: &mut [Rtu], end: Instant) -> Result<(), String> {
    let deaf = rtus.iter_mut().filter_map(|rtu| hears(rtu, end).err());
    none(deaf.collect())
}

fn hears(rtu: &mut Rtu, end: Instant) -> Result<(), String> {
    while past(rtu)?["waits"] == true {
        if Instant::now() >= end {
            let (ep, most) = (&rtu.0, HOLD.as_secs());
            return Err(format!("{ep}: it went back, but it does not hear that the plant did, and stands still for up to {most} s: is the provider's stream its <input>?"));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

fn none(failed: Vec<String>) -> Result<(), String> {
    match failed.is_empty() {
        true => Ok(()),
        false => Err(failed.join("\n")),
    }
}

/// What a device says about its past, from its `STATUS`.
fn past((ep, req): &mut Rtu) -> Result<Json, String> {
    let at = |e: String| format!("{ep}: {e}");
    let status = command(&mut **req, "STATUS").map_err(at)?;
    let mut status: Json = serde_json::from_str(&status).map_err(|e| at(e.to_string()))?;
    Ok(status["rewind"].take())
}

/// The plant times a device can go back to.
fn kept(rtu: &mut Rtu) -> Result<(f64, f64), String> {
    let past = past(rtu)?;
    let at = |e: String| format!("{}: {e}", rtu.0);
    match (past.is_null(), past["from"].as_f64(), past["to"].as_f64()) {
        (true, ..) => Err(at(
            r#"rewind is off: its config needs <control rewind="true"/>"#.into(),
        )),
        (_, Some(from), Some(to)) => Ok((from, to)),
        _ => Err(at(
            "it heard no plant time yet: is the provider's `run --rewind` stream its <input>?"
                .into(),
        )),
    }
}

fn reaches((from, to): (f64, f64), t: f64) -> Result<(), String> {
    match from <= t && t <= to {
        true => Ok(()),
        false => Err(format!(
            "it cannot go back to {t:.3} s: it has {from:.3} s to {to:.3} s"
        )),
    }
}

/// A held plant. Dropped before `go`, it runs on from where it was.
struct Plant {
    talk: BufReader<UnixStream>,
    now: f64,
    to: f64,
}

impl Plant {
    fn hold(sock: &Path, seconds: u32) -> Result<Plant, String> {
        let s = UnixStream::connect(sock).map_err(|e| format!("{}: {e}", sock.display()))?;
        s.set_read_timeout(Some(Duration::from_secs(10)))
            .map_err(|e| e.to_string())?;
        let mut talk = BufReader::new(s);
        let text = exchange(&mut talk, &format!("rewind\t{seconds}"))?;
        let mut times = text.split('\t').map_while(|t| t.parse().ok());
        match (times.next(), times.next()) {
            (Some(now), Some(to)) => Ok(Plant { talk, now, to }),
            _ => Err(format!("unexpected answer `{text}`")),
        }
    }

    /// Put it back and let it run: the plant time it is at, and how many waiting writes were dropped.
    fn go(mut self) -> Result<(String, String), String> {
        let text = exchange(&mut self.talk, "go")?;
        let (at, dropped) = text.split_once('\t').unwrap_or((&text, "0"));
        Ok((at.into(), dropped.into()))
    }
}

/// One line to the provider and its answer.
pub(crate) fn exchange(talk: &mut BufReader<UnixStream>, line: &str) -> Reply {
    let mut answer = String::new();
    let sent = talk.get_mut().write_all(format!("{line}\n").as_bytes());
    sent.and_then(|()| talk.read_line(&mut answer))
        .map_err(|e| e.to_string())?;
    let answer = answer.trim_end();
    match answer.strip_prefix("ok\t") {
        Some(text) => Ok(text.into()),
        None if answer.is_empty() => Err("the provider hung up".into()),
        None => Err(answer.trim_start_matches("error: ").into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Value;
    use std::os::unix::net::UnixListener;
    use std::sync::Arc;

    const PLANT: &str =
        "version: 1\ndt: 0.5\ninputs:\n  u: {type: analog, default: 1}\nstates:\n  x: {ode: u, init: 0}\noutputs:\n  u: {type: analog}\n  x: {type: analog}\n";

    fn plant(ticks: usize) -> Model {
        let mut m = Model::load(PLANT).unwrap();
        m.keep_past().unwrap();
        (0..ticks).for_each(|_| m.step(0.5));
        m
    }

    fn queue(sh: &Mutex<Shared>) {
        lock(sh).queue.push(("u".into(), Value::Analog(9.0)));
    }

    /// One turn of the engine with `a` on its desk.
    fn turn(d: &mut Desk, m: &mut Model, sh: &Mutex<Shared>, a: Ask) -> (Turn, Reply) {
        let (tx, rx) = mpsc::channel();
        let engine = lock(&ENGINE).clone().unwrap();
        engine.send(Call::Rewind(a, tx)).unwrap();
        (d.turn(m, sh), rx.recv().unwrap())
    }

    /// The desk is one per process, so everything that needs one is in this test.
    #[test]
    fn a_plant_is_held_goes_back_and_runs_on() {
        assert!(ask(Ask::Go).unwrap_err().contains("only `ferrofire run`"));
        let (mut m, sh, mut d) = (plant(21), Mutex::new(Shared::default()), desk());
        assert_eq!(d.turn(&mut m, &sh), Turn::Run);
        let (t, r) = turn(&mut d, &mut m, &sh, Ask::Go);
        assert_eq!((t, r), (Turn::Run, Err("the plant is not held".into())));

        let (t, r) = turn(&mut d, &mut m, &sh, Ask::Hold(4));
        assert_eq!((t, r), (Turn::Held, Ok("10.000\t6.000".into())));
        let (t, r) = turn(&mut d, &mut m, &sh, Ask::Hold(1));
        assert_eq!(
            (t, r),
            (Turn::Held, Err("another rewind is running".into()))
        );
        queue(&sh);
        assert_eq!(d.turn(&mut m, &sh), Turn::Held);
        assert_eq!(m.time, 10.5, "a held plant stands still");
        let (t, r) = turn(&mut d, &mut m, &sh, Ask::Release);
        assert_eq!((t, r), (Turn::Run, Ok(String::new())));
        assert_eq!((m.time, lock(&sh).queue.len()), (10.5, 1), "as it was");

        turn(&mut d, &mut m, &sh, Ask::Hold(4)).1.unwrap();
        queue(&sh);
        set_plant_time(10.0);
        let (t, r) = turn(&mut d, &mut m, &sh, Ask::Go);
        assert_eq!((t, r), (Turn::Back, Ok("6.000\t2".into())));
        assert_eq!((m.time, m.get("x")), (6.0, Some(Value::Analog(6.0))));
        assert!(lock(&sh).queue.is_empty());
        assert_eq!(
            plant_time(),
            Some((10.0, 0)),
            "still the snapshot of before"
        );
        set_plant_time(10.0);
        assert_eq!(
            plant_time(),
            Some((10.0, 1)),
            "the same time, after a rewind"
        );
        assert_eq!(d.turn(&mut m, &sh), Turn::Run);

        // a client that is gone before the answer does not leave the plant held
        lock(&ENGINE)
            .clone()
            .unwrap()
            .send(Call::Rewind(Ask::Hold(1), mpsc::channel().0))
            .unwrap();
        assert_eq!(d.turn(&mut m, &sh), Turn::Run);

        // a plant that `ferrofire break` stopped goes back too, and is stopped again after one step
        let mut other = plant(21);
        let brk = |d: &mut Desk, m: &mut Model, ask| {
            let (tx, rx) = mpsc::channel();
            let engine = lock(&ENGINE).clone().unwrap();
            engine.send(Call::Break(ask, tx)).unwrap();
            let turn = d.turn(m, &sh);
            rx.recv().unwrap().unwrap();
            turn
        };
        let layers = breakpoint::Layers::default();
        let now = breakpoint::Ask::Stop { when: None, layers };
        assert_eq!(brk(&mut d, &mut other, now), Turn::Stopped);
        let (t, _) = turn(&mut d, &mut other, &sh, Ask::Hold(4));
        assert_eq!(t, Turn::Held, "a rewind comes first");
        assert_eq!(turn(&mut d, &mut other, &sh, Ask::Go).0, Turn::Back);
        d.ran(&mut other, &sh);
        assert_eq!(d.turn(&mut other, &sh), Turn::Stopped);
        let go = breakpoint::Ask::Continue;
        assert_eq!(brk(&mut d, &mut other, go), Turn::Run);

        // the control socket's side, with a live engine
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let done = stop.clone();
        let engine = std::thread::spawn(move || {
            let mut turns = vec![];
            while !done.load(Ordering::Relaxed) {
                turns.push(d.turn(&mut m, &sh));
                std::thread::sleep(Duration::from_millis(1));
            }
            (turns, m.time)
        });
        let client = |seconds: &str, then: &str| {
            let (a, b) = UnixStream::pair().unwrap();
            let seconds = seconds.to_string();
            let t = std::thread::spawn(move || talk(&b, &seconds));
            let mut r = BufReader::new(a);
            let mut said = String::new();
            r.read_line(&mut said).unwrap();
            r.get_mut().write_all(then.as_bytes()).unwrap();
            // after a refusal the other end may be gone, and macOS says so
            let _ = r.get_mut().shutdown(std::net::Shutdown::Write);
            r.read_line(&mut said).unwrap();
            t.join().unwrap();
            said
        };
        for bad in ["0\n", "601\n", "x\n", "\n"] {
            assert_eq!(client(bad, ""), "error: rewind takes 1 to 600 seconds\n");
        }
        assert!(client("600\n", "").starts_with("error: no checkpoint for plant time"));
        assert_eq!(
            client("1\n", ""),
            "ok\t5.500\t4.000\n",
            "gone: nothing happens"
        );
        assert_eq!(client("1\n", "no\n"), "ok\t5.500\t4.000\n");
        assert_eq!(client("1\n", "go\n"), "ok\t5.500\t4.000\nok\t4.000\t0\n");
        stop.store(true, Ordering::Relaxed);
        let (turns, time) = engine.join().unwrap();
        assert!(turns.last() != Some(&Turn::Held) && time == 4.0);
        assert!(turns.contains(&Turn::Held));
        assert_eq!(ask(Ask::Go).unwrap_err(), "the engine has stopped");
    }

    type Events = Arc<Mutex<Vec<String>>>;

    /// A field device's control port that answers from a list and notes what it was asked.
    struct Port(Events, Vec<&'static str>);
    impl Requester for Port {
        fn call(&mut self, req: &[u8]) -> Result<Vec<u8>, String> {
            let said = String::from_utf8_lossy(req).replace('\0', "");
            lock(&self.0).push(said);
            match self.1.remove(0) {
                "" => Err("no answer".into()),
                r => Ok(crate::bennu::with_nul(r.into())),
            }
        }
    }

    /// `ferrofire rewind 4` against a provider that says `plant` and devices that answer as listed: what happened in which
    /// order, what it printed, and how it ended.
    fn client(
        plant: [&'static str; 2],
        devices: &[&[&'static str]],
    ) -> (Vec<String>, Vec<String>, Reply) {
        static N: AtomicU64 = AtomicU64::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let sock = std::env::temp_dir().join(format!("ff-rw-{}-{n}.sock", std::process::id()));
        let _ = std::fs::remove_file(&sock);
        let (l, events) = (UnixListener::bind(&sock).unwrap(), Events::default());
        let log = events.clone();
        let provider = std::thread::spawn(move || {
            let mut s = BufReader::new(l.accept().unwrap().0);
            for answer in plant {
                let mut line = String::new();
                s.read_line(&mut line).unwrap();
                let gone = line.is_empty();
                lock(&log).push(if gone {
                    "gone".into()
                } else {
                    line.replace('\n', "")
                });
                if gone {
                    return;
                }
                s.get_mut().write_all(answer.as_bytes()).unwrap();
            }
        });
        let port = |(i, d): (usize, &&[&'static str])| {
            let p: Box<dyn Requester> = Box::new(Port(events.clone(), d.to_vec()));
            (format!("rtu{i}"), p)
        };
        let mut rtus: Vec<_> = devices.iter().enumerate().map(port).collect();
        let mut out = vec![];
        let r = rewind(&sock, 4, &mut rtus, &mut |l| out.push(l));
        if lock(&events).iter().any(|e| e.starts_with("rewind\t")) {
            provider.join().unwrap();
        }
        let _ = std::fs::remove_file(&sock);
        let events = lock(&events).clone();
        (events, out, r.map(|()| String::new()))
    }

    const HELD: &str = "ok\t10.000\t6.000\n";
    const KEEPS: &str = r#"ACK={"rewind":{"from":6.0,"to":9.9}}"#;

    #[test]
    fn the_plant_is_held_then_the_devices_go_back_then_the_plant() {
        let rtu: &[&str] = &[KEEPS, "ACK=6.200"];
        let (events, out, r) = client([HELD, "ok\t6.000\t3\n"], &[rtu, rtu]);
        let want = [
            "STATUS",
            "STATUS",
            "rewind\t4",
            "REWIND=6.000",
            "REWIND=6.000",
            "go",
        ];
        assert_eq!(
            (events, r),
            (want.map(String::from).to_vec(), Ok(String::new()))
        );
        let want = [
            "plant: held at 10.000 s",
            "rtu0: back at 6.200 s",
            "rtu1: back at 6.200 s",
            "plant: back at 6.000 s, 3 waiting writes dropped",
        ];
        assert_eq!(out, want);
    }

    #[test]
    fn what_a_device_answers_cannot_draw_on_the_terminal() {
        let forged = "ACK=6.2\x1b[2K\nrtu1: back at 6.200";
        let (_, out, r) = client(
            [HELD, "ok\t6.000\t3\n"],
            &[&[KEEPS, forged], &[KEEPS, "ERR=no\x1b[2K\r"]],
        );
        assert_eq!(out[1], "rtu0: back at 6.2 [2K rtu1: back at 6.200 s");
        assert_eq!(r.unwrap_err(), "rtu1: NOT put back: no [2K ");
    }

    #[test]
    fn a_device_that_cannot_go_there_stops_it_before_anything_changed() {
        for (status, why) in [
            (
                r#"ACK={"rewind":null}"#,
                r#"rtu1: rewind is off: its config needs <control rewind="true"/>"#,
            ),
            (
                r#"ACK={"rewind":{"from":null,"to":3}}"#,
                "rtu1: it heard no plant time yet",
            ),
            ("ACK={", "rtu1: "),
            ("ERR=no", "rtu1: no"),
            ("", "rtu1: no answer"),
        ] {
            let (events, out, r) = client([HELD, ""], &[&[KEEPS], &[status]]);
            assert_eq!((events.join(" "), out.len()), ("STATUS STATUS".into(), 0));
            let e = r.unwrap_err();
            assert!(
                e.starts_with(why) && e.ends_with("nothing was put back"),
                "{e}"
            );
        }
        for span in [
            r#"ACK={"rewind":{"from":6.1,"to":9}}"#,
            r#"ACK={"rewind":{"from":1,"to":5.9}}"#,
        ] {
            let (events, out, r) = client([HELD, ""], &[&[KEEPS], &[span]]);
            assert_eq!(
                events.join(" "),
                "STATUS STATUS rewind\t4 gone",
                "the plant is let go"
            );
            let e = r.unwrap_err();
            assert!(
                e.starts_with("rtu1: it cannot go back to 6.000 s: it has "),
                "{e}"
            );
            assert!(out.is_empty() && e.ends_with("nothing was put back"), "{e}");
        }
    }

    #[test]
    fn a_device_that_fails_in_the_middle_is_loud_and_the_rest_goes_back() {
        let (events, out, r) = client(
            [HELD, "ok\t6.000\t0\n"],
            &[&[KEEPS, ""], &[KEEPS, "ACK=6.100"]],
        );
        assert_eq!(events.last().unwrap(), "go");
        assert_eq!((out[1].as_str(), out.len()), ("rtu1: back at 6.100 s", 3));
        assert_eq!(r.unwrap_err(), "rtu0: NOT put back: no answer");
    }

    #[test]
    fn a_device_that_does_not_hear_that_the_plant_went_back_is_an_error() {
        const WAITS: &str = r#"ACK={"rewind":{"from":6.0,"to":6.0,"waits":true}}"#;
        const HEARD: &str = r#"ACK={"rewind":{"from":6.0,"to":6.1,"waits":false}}"#;
        let after = |devices: &[&[&'static str]], patience: u64| {
            let port = |(i, d): (usize, &&[&'static str])| -> Rtu {
                (
                    format!("rtu{i}"),
                    Box::new(Port(Events::default(), d.to_vec())),
                )
            };
            let mut rtus: Vec<_> = devices.iter().enumerate().map(port).collect();
            all_hear(&mut rtus, Instant::now() + Duration::from_secs(patience))
        };
        let older = KEEPS;
        assert_eq!(
            after(&[&[WAITS, WAITS, HEARD], &[HEARD], &[older]], 60),
            Ok(())
        );
        let e = after(&[&[WAITS], &[HEARD], &[""], &[WAITS]], 0).unwrap_err();
        let lines: Vec<_> = e.lines().collect();
        assert_eq!((lines.len(), lines[1]), (3, "rtu2: no answer"));
        for (line, rtu) in [(lines[0], "rtu0"), (lines[2], "rtu3")] {
            let want = format!("{rtu}: it went back, but it does not hear that the plant did");
            assert!(line.starts_with(&want), "{e}");
        }
    }

    #[test]
    fn a_provider_that_refuses_or_hangs_up_is_an_error() {
        let refused = client(["error: rewind is off\n", ""], &[]).2.unwrap_err();
        assert_eq!(refused, "plant: rewind is off\nnothing was put back");
        let odd = client(["ok\tx\n", ""], &[]).2.unwrap_err();
        assert!(odd.starts_with("plant: unexpected answer `x`"), "{odd}");
        let late = client([HELD, "error: the plant is not held\n"], &[])
            .2
            .unwrap_err();
        assert_eq!(late, "plant: NOT put back: the plant is not held");
        assert_eq!(
            client([HELD, ""], &[]).2.unwrap_err(),
            "plant: NOT put back: the provider hung up"
        );
    }
}
