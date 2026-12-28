//! `ferrofire break`, `ferrofire step` and `ferrofire continue`: a debugger for a running provider (docs/tools.md "Break, step
//! and continue"). The plant stops after the first step that makes a condition true. Until it runs on, the engine publishes the
//! state it stopped in again and again, and the writes that come in wait in the queue.
//!
//! The commands reach the engine through the control socket of `ferrofire log`, which is local to the host: `break <JSON of
//! Ask>`, and one JSON object back that says how the plant is. At each stop the provider itself reads the field devices and OPC
//! UA servers it was told of, once, so what they had at that moment is still there when somebody asks.

use crate::bennu::{fmt_value, Shared};
use crate::expr::Node;
use crate::hint::lock;
use crate::model::{Model, Value};
use crate::rewind::{ask_break, command, exchange, say, Reply, Turn};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};
use std::collections::{BTreeMap, HashSet};
use std::io::BufReader;
use std::num::NonZeroU64;
use std::os::unix::net::UnixStream;
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::Duration;

/// How long a field device may take for one answer. The plant stands still, but a table that is late helps nobody.
const DEVICE_MS: i32 = 2_000;
/// The longest the client waits for an answer, except for the end of a `step`: a provider that hangs is an error.
const ANSWER: Duration = Duration::from_secs(60);
/// The newest writes of a field device that the client shows.
const LOG: usize = 5;

/// What the control socket asks of the engine.
#[derive(Debug, Serialize, Deserialize)]
pub enum Ask {
    /// Stop where the expression is true, or at once when there is none, and read these layers at each stop.
    Stop {
        when: Option<String>,
        layers: Layers,
    },
    /// Forget the expression and the layers. A plant that stands still stays so.
    Clear,
    Step(NonZeroU64),
    Continue,
    Status,
}

/// The hosts whose values are shown next to the plant's.
#[derive(Debug, Default, Clone, Serialize, Deserialize, clap::Args)]
pub struct Layers {
    /// Control port of a field device, or of a gateway (`ferrofire opc --control`), to read at each stop, repeatable
    #[arg(long, value_name = "ENDPOINT", value_parser = endpoint, conflicts_with_all = ["status", "clear"])]
    fd: Vec<String>,
    /// OPC UA server to read at each stop, repeatable
    #[arg(long, value_name = "URL", value_parser = endpoint, conflicts_with_all = ["status", "clear"])]
    opc: Vec<String>,
}

impl Layers {
    fn is_empty(&self) -> bool {
        self.fd.is_empty() && self.opc.is_empty()
    }
}

/// A typing error is to show now, not when the plant stops.
fn endpoint(s: &str) -> Result<String, String> {
    match s.contains("://") {
        true => Ok(s.into()),
        false => Err("expected tcp://host:port or opc.tcp://host:port".into()),
    }
}

// ---- the engine's side ---------------------------------------------------------------------------------------

/// A condition, and whether it was true after the last step. It fires when it turns true, so not again until it was false.
struct When {
    text: String,
    node: Node,
    was: bool,
}

impl When {
    fn fires(&mut self, model: &Model) -> bool {
        let is = model.holds(&self.node);
        !std::mem::replace(&mut self.was, is) && is
    }
}

#[derive(Default)]
enum State {
    #[default]
    Running,
    Stopped,
    /// The steps to go, and who waits for the end of them.
    Stepping(u64, mpsc::Sender<Reply>),
}

/// What the layers had when the plant stopped.
#[derive(Default)]
struct Seen {
    at: Layers,
    read: OnceLock<Vec<Json>>,
}

impl Seen {
    /// Read them, the first time. A second caller waits for the first.
    fn read(&self) -> &[Json] {
        self.read.get_or_init(|| read_all(&self.at))
    }
}

/// Between two ticks of the engine: whether the plant steps.
#[derive(Default)]
pub(crate) struct Breaker {
    when: Option<When>,
    layers: Layers,
    state: State,
    /// Of the last stop: why, and what the layers had.
    why: String,
    seen: Arc<Seen>,
}

impl Breaker {
    pub fn turn(&self, sh: &Mutex<Shared>) -> Turn {
        if !matches!(self.state, State::Stopped) {
            return Turn::Run;
        }
        newest(&mut lock(sh).queue);
        Turn::Stopped
    }

    /// Do what is asked and answer with how the plant is then; a step answers when it is done.
    pub fn take(
        &mut self,
        ask: Ask,
        reply: mpsc::Sender<Reply>,
        model: &mut Model,
        sh: &Mutex<Shared>,
    ) {
        let steps = match &ask {
            Ask::Step(n) => Some(n.get()),
            _ => None,
        };
        match (self.obey(ask, model, sh), steps) {
            (Err(e), _) => drop(reply.send(Err(e))),
            (Ok(()), Some(n)) => self.state = State::Stepping(n, reply),
            (Ok(()), None) => self.tell(reply, model, sh),
        }
    }

    fn obey(&mut self, ask: Ask, model: &mut Model, sh: &Mutex<Shared>) -> Result<(), String> {
        if model.drives_hardware() {
            return Err(
                "the plant drives hardware devices, and they would not stop with it".into(),
            );
        }
        match ask {
            Ask::Stop { when, layers } => self.set(when, layers, model, sh),
            Ask::Clear => {
                (self.when, self.layers) = Default::default();
                Ok(())
            }
            Ask::Step(_) => self.stands(),
            Ask::Continue => self.stands().map(|()| self.state = State::Running),
            Ask::Status => Ok(()),
        }
    }

    fn stands(&self) -> Result<(), String> {
        match self.state {
            State::Stopped => Ok(()),
            State::Running => {
                Err("the plant runs: `ferrofire break --now` or a condition stops it".into())
            }
            State::Stepping(n, _) => Err(format!(
                "a step is not done yet, {n} to go: `ferrofire break --now` ends it"
            )),
        }
    }

    fn set(
        &mut self,
        when: Option<String>,
        layers: Layers,
        model: &mut Model,
        sh: &Mutex<Shared>,
    ) -> Result<(), String> {
        let mut why = Some("break --now".to_string());
        if let Some(text) = when {
            let node = model.condition(&text)?;
            let was = model.holds(&node);
            why = was.then(|| text.clone());
            self.when = Some(When { text, node, was });
        }
        if !layers.is_empty() {
            self.layers = layers;
        }
        if let Some(why) = why {
            self.stop(why, model, sh);
        }
        Ok(())
    }

    /// After each tick that stepped the model.
    pub fn ran(&mut self, model: &mut Model, sh: &Mutex<Shared>) {
        let fired = self.when.as_mut().is_some_and(|w| w.fires(model));
        let why = match &mut self.state {
            State::Running if !fired => return,
            State::Running => self.when.as_ref().map(|w| w.text.clone()),
            State::Stepping(n, _) if *n > 1 => {
                *n -= 1;
                return;
            }
            State::Stepping(..) => Some("the steps are done".into()),
            State::Stopped => Some("it was put back".into()), // a rewind runs one step
        };
        self.stop(why.unwrap_or_default(), model, sh);
    }

    fn stop(&mut self, why: String, model: &mut Model, sh: &Mutex<Shared>) {
        crate::bennu::show_stopped(model, sh);
        println!("Info: break: stopped at {:.3} s: {why}", model.time);
        self.why = why;
        self.seen = Arc::new(Seen {
            at: self.layers.clone(),
            ..Seen::default()
        });
        if !self.layers.is_empty() {
            let seen = self.seen.clone();
            std::thread::spawn(move || {
                seen.read();
            });
        }
        let before = std::mem::replace(&mut self.state, State::Stopped);
        if let State::Stepping(_, reply) = before {
            self.tell(reply, model, sh);
        }
    }

    /// Answer with how the plant is. When the layers are not all read yet, the answer comes from a thread that waits for them.
    fn tell(&self, reply: mpsc::Sender<Reply>, model: &Model, sh: &Mutex<Shared>) {
        let mut said = self.status(model, sh);
        let seen = self.seen.clone();
        if !matches!(self.state, State::Stopped) || seen.at.is_empty() {
            let _ = reply.send(Ok(said.to_string()));
            return;
        }
        std::thread::spawn(move || {
            said["layers"] = json!(seen.read());
            let _ = reply.send(Ok(said.to_string()));
        });
    }

    fn status(&self, model: &Model, sh: &Mutex<Shared>) -> Json {
        let sh = &mut lock(sh);
        let when = self.when.as_ref();
        let mut said = json!({
            "time": model.time,
            "break": when.map(|w| json!({"when": w.text, "true": w.was})),
        });
        match &self.state {
            State::Running => {}
            State::Stepping(n, _) => said["to_go"] = json!(n),
            State::Stopped => {
                newest(&mut sh.queue);
                said["why"] = json!(self.why);
                said["waiting"] = pairs(&sh.queue);
                said["tags"] = pairs(&sh.snap);
            }
        }
        said
    }
}

fn pairs(points: &[(String, Value)]) -> Json {
    (points.iter())
        .map(|(t, v)| json!([t, fmt_value(*v)]))
        .collect()
}

/// Keep the last write of each tag. The next step takes them all at once, so an earlier one would change nothing, and a field
/// device that does not see its command arrive sends it again every few seconds for as long as the plant stands still.
fn newest(queue: &mut Vec<(String, Value)>) {
    let mut seen = HashSet::new();
    queue.reverse();
    queue.retain(|(tag, _)| seen.insert(tag.clone()));
    queue.reverse();
}

// ---- the other layers ----------------------------------------------------------------------------------------

/// Every layer at the same time, in the order of the command line. One that does not answer has an `error`.
fn read_all(at: &Layers) -> Vec<Json> {
    type Read = fn(&str) -> Result<Json, String>;
    let fd = at.fd.iter().map(|ep| (ep, read_fd as Read));
    let opc = at.opc.iter().map(|ep| (ep, read_opc as Read));
    std::thread::scope(|s| {
        let all: Vec<_> = fd
            .chain(opc)
            .map(|(ep, read)| (ep, s.spawn(move || read(ep))))
            .collect();
        all.into_iter()
            .map(|(ep, reading)| {
                let got = reading.join().unwrap_or_else(|_| Err("not read".into()));
                let mut layer = got.unwrap_or_else(|e| json!({"error": e}));
                layer["at"] = json!(ep);
                layer
            })
            .collect()
    })
}

/// A field device by its control port: `status`, `log`, and `values` as `[tag, provider tag or null, value]`.
fn read_fd(ep: &str) -> Result<Json, String> {
    let mut req = crate::transport::requester(ep, DEVICE_MS)?;
    let mut json_of = |line: &str| -> Result<Json, String> {
        serde_json::from_str(&command(&mut *req, line)?).map_err(|e| format!("{line}: {e}"))
    };
    let (status, log) = (json_of("STATUS")?, json_of("LOG=0")?);
    let points = json_of("POINTS").unwrap_or_default(); // an older device has no such verb
    let mut values = vec![];
    for r in crate::pull::requests(&crate::top::fd_query(&mut *req)?) {
        let msg = crate::pull::read_chunk(&mut *req, &r)?;
        let pairs = msg.split(',').filter_map(|p| p.split_once(':'));
        values.extend(pairs.map(|(tag, v)| json!([tag, points[tag], v])));
    }
    let name = status["name"].clone();
    Ok(json!({"name": name, "status": status, "log": log, "values": values}))
}

/// The nodes of an OPC UA server, with the status in place of a value that is not good.
#[cfg(feature = "proto-opcua")]
fn read_opc(url: &str) -> Result<Json, String> {
    use crate::opc::{client, top};
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    rt.map_err(|e| e.to_string())?.block_on(async {
        let (session, handle) = client::connect(url, "ferrofire-break", client::WAIT).await?;
        let read = async {
            let ids = client::ls(&session).await?;
            let values = client::read(&session, &ids).await?;
            let shown = ids.iter().zip(&values).map(|(id, v)| {
                let text = match &v.value {
                    Some(x) if v.status().is_good() => x.to_string(),
                    _ => v.status().to_string(),
                };
                json!([top::name(id), null, text])
            });
            Ok(json!({"name": "opc", "values": shown.collect::<Vec<_>>()}))
        }
        .await;
        client::bye(session, handle).await;
        read
    })
}

#[cfg(not(feature = "proto-opcua"))]
fn read_opc(_: &str) -> Result<Json, String> {
    Err("this build has no `proto-opcua` feature".into())
}

// ---- the control socket's side -------------------------------------------------------------------------------

/// One command on the control socket, from the JSON of its first line on.
pub fn talk(s: &UnixStream, ask: &str) {
    let ask = serde_json::from_str(ask).map_err(|e| format!("break: {e}"));
    say(s, &ask.and_then(ask_break));
}

// ---- the commands --------------------------------------------------------------------------------------------

const USAGE: &str = "ferrofire break 'EXPRESSION' | --now | --status | --clear [--fd tcp://RTU:1340]... [--opc opc.tcp://GATEWAY:4840]... | ferrofire step N | ferrofire continue (on the provider's host; all take --pid N | --name NAME)";

/// Which provider of this host.
#[derive(Debug, clap::Args)]
pub struct Provider {
    /// Process id of the provider, when several run on this host
    #[arg(long, value_name = "N")]
    pid: Option<u32>,
    /// Name of the provider's control socket
    #[arg(long, default_value = "run")]
    name: String,
}

#[derive(Debug, clap::Args)]
pub struct BreakCli {
    #[command(flatten)]
    what: What,
    #[command(flatten)]
    layers: Layers,
    #[command(flatten)]
    provider: Provider,
}

#[derive(Debug, clap::Args)]
#[group(required = true, multiple = false)]
struct What {
    /// Stop after the first step that makes this true, in the expression language of the model: 'lock.height > 14 && lowergate.open == 1'
    #[arg(value_name = "EXPRESSION")]
    when: Option<String>,
    /// Stop now
    #[arg(long)]
    now: bool,
    /// Show whether the plant stands still, the writes that wait, and the table of the last stop
    #[arg(long)]
    status: bool,
    /// Forget the condition, --fd and --opc. A plant that stands still stays so
    #[arg(long)]
    clear: bool,
}

#[derive(Debug, clap::Args)]
pub struct StepCli {
    /// Model steps to run
    #[arg(value_name = "N")]
    steps: NonZeroU64,
    #[command(flatten)]
    provider: Provider,
}

pub fn break_main(a: BreakCli) {
    let ask = match a.what {
        What { status: true, .. } => Ask::Status,
        What { clear: true, .. } => Ask::Clear,
        What { when, .. } => Ask::Stop {
            when,
            layers: a.layers,
        },
    };
    main("break", &a.provider, &ask);
}

pub fn step_main(a: StepCli) {
    main("step", &a.provider, &Ask::Step(a.steps));
}

pub fn continue_main(a: Provider) {
    main("continue", &a, &Ask::Continue);
}

fn main(cmd: &str, at: &Provider, ask: &Ask) {
    crate::bennu::exit_on_err(cmd, USAGE, run(at, ask).map(|said| print!("{said}")));
}

fn run(at: &Provider, ask: &Ask) -> Result<String, String> {
    let sock = crate::log::pick(&crate::log::run_dirs(), at.pid, Some(&at.name))?;
    let s = UnixStream::connect(&sock).map_err(|e| format!("{}: {e}", sock.display()))?;
    let wait = (!matches!(ask, Ask::Step(_))).then_some(ANSWER);
    s.set_read_timeout(wait).map_err(|e| e.to_string())?;
    let line = serde_json::to_string(ask).map_err(|e| e.to_string())?;
    let said = exchange(&mut BufReader::new(s), &format!("break\t{line}"))?;
    let said = serde_json::from_str(&said).map_err(|e| format!("unexpected answer: {e}"))?;
    Ok(text(&said))
}

/// What the client prints for the answer of the provider.
fn text(said: &Json) -> String {
    let t = said["time"].as_f64().unwrap_or(f64::NAN);
    let stopped = said["why"].as_str();
    let mut out = match (stopped, said["to_go"].as_u64()) {
        (Some(why), _) => format!("stopped at {t:.3} s: {why}\n"),
        (_, Some(n)) => format!("at {t:.3} s, {n} steps to go\n"),
        _ => format!("runs, at {t:.3} s\n"),
    };
    let when = &said["break"];
    out += &match (when["when"].as_str(), when["true"] == true) {
        (None, _) => "no condition is set\n".into(),
        (Some(w), false) => format!("stops when: {w}\n"),
        (Some(w), true) => format!("stops when: {w} (true now, so it must be false once first)\n"),
    };
    if stopped.is_some() {
        out += &waiting(&said["waiting"]);
        let layers = items(&said["layers"]);
        out.extend(layers.iter().map(layer));
        out += &table(items(&said["tags"]), layers);
    }
    // names and reasons come from hosts that anybody may have written to: no escape sequence reaches the terminal
    out.retain(|c| c == '\n' || !c.is_control());
    out
}

fn items(j: &Json) -> &[Json] {
    j.as_array().map_or(&[], Vec::as_slice)
}

fn str_of(j: &Json) -> &str {
    j.as_str().unwrap_or_default()
}

fn waiting(writes: &Json) -> String {
    let all: Vec<_> = (items(writes).iter())
        .map(|w| format!("{}={}", str_of(&w[0]), str_of(&w[1])))
        .collect();
    match all.is_empty() {
        true => "no writes wait\n".into(),
        false => format!("writes that wait for the next step: {}\n", all.join(", ")),
    }
}

/// A layer in a few lines: how it is, and its newest writes.
fn layer(l: &Json) -> String {
    let at = str_of(&l["at"]);
    if let Some(e) = l["error"].as_str() {
        return format!("{at}: not read: {e}\n");
    }
    let mut out = format!("{at}: {}", str_of(&l["name"]));
    let status = &l["status"];
    if let Some(ok) = status["provider_ok"].as_bool() {
        let provider = if ok { "answers" } else { "does not answer" };
        let queued = &status["queued"];
        out += &format!(": the provider {provider}, {queued} writes queued");
    }
    out.push('\n');
    let log = items(&l["log"]);
    for w in &log[log.len().saturating_sub(LOG)..] {
        let [tag, by, via, state, why] =
            ["tag", "by", "via", "state", "reason"].map(|k| str_of(&w[k]));
        let line = format!(
            "  write {}: {tag}={} by {by} over {via}: {state} {why}",
            w["seq"], w["value"]
        );
        out += &format!("{}\n", line.trim_end());
    }
    out
}

/// One row for each tag, by name: the model, then each layer that was read.
fn table(tags: &[Json], layers: &[Json]) -> String {
    let known: HashSet<&str> = tags.iter().map(|t| str_of(&t[0])).collect();
    let read: Vec<_> = layers.iter().filter(|l| l["error"].is_null()).collect();
    let mut head = vec!["TAG".to_string(), "MODEL".into()];
    head.extend(read.iter().map(|l| str_of(&l["name"]).to_string()));
    // tag -> for each column after the first, the `(name there, value)` pairs that belong to it
    let mut rows: BTreeMap<&str, Vec<Vec<(&str, String)>>> = BTreeMap::new();
    let model = tags.iter().map(|t| (0, str_of(&t[0]), &t[0], &t[1]));
    let others = (read.iter().enumerate())
        .flat_map(|(i, l)| items(&l["values"]).iter().map(move |v| (i + 1, v)))
        .map(|(i, v)| (i, str_of(&v[0]), row_of(v, &known), &v[2]));
    let model = model.map(|(i, name, _, v)| (i, name, name, v));
    for (i, name, row, v) in model.chain(others) {
        let cells = rows
            .entry(row)
            .or_insert_with(|| vec![vec![]; head.len() - 1]);
        cells[i].push((name, short(str_of(v))));
    }
    let mut lines = vec![head];
    lines.extend(rows.iter().map(|(tag, cells)| {
        let mut line = vec![tag.to_string()];
        line.extend(cells.iter().map(|c| cell(c)));
        line
    }));
    aligned(&lines)
}

/// The tag of the model that a value of a layer belongs to: the point the device says it stands for, else the longest tag that
/// ends its name (`rtu-1.lock.height` of a gateway is `lock.height`), else its own name.
fn row_of<'a>(value: &'a Json, known: &HashSet<&'a str>) -> &'a str {
    if let Some(point) = value[1].as_str() {
        return point;
    }
    let name = str_of(&value[0]);
    let ends = (name.match_indices('.')).map(|(i, _)| &name[i + 1..]);
    let mut from_longest = std::iter::once(name).chain(ends);
    from_longest.find(|n| known.contains(n)).unwrap_or(name)
}

/// Six digits tell one plant state from the next. A register or a float32 has no more, so all layers read alike.
fn short(v: &str) -> String {
    match v.parse::<f64>() {
        Ok(x) if x.is_finite() => {
            (format!("{x:.5e}").parse::<f64>()).map_or(v.into(), |x| x.to_string())
        }
        _ => v.into(),
    }
}

/// The value when all agree, else each with its name.
fn cell(values: &[(&str, String)]) -> String {
    match values {
        [] => "-".into(),
        [(_, v), rest @ ..] if rest.iter().all(|r| r.1 == *v) => v.clone(),
        _ => {
            let each: Vec<_> = values.iter().map(|(n, v)| format!("{n}={v}")).collect();
            each.join(" ")
        }
    }
}

fn aligned(lines: &[Vec<String>]) -> String {
    let width = |i: usize| lines.iter().map(|l| l[i].len()).max().unwrap_or(0);
    let widths: Vec<_> = (0..lines[0].len()).map(width).collect();
    let line = |l: &Vec<String>| {
        let cells = l.iter().zip(&widths).map(|(c, &w)| format!("{c:<w$}  "));
        format!("{}\n", cells.collect::<String>().trim_end())
    };
    lines.iter().map(line).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLANT: &str =
        "version: 1\ndt: 0.5\ninputs:\n  u: {type: analog, default: 1}\nstates:\n  x: {ode: u, init: 0}\noutputs:\n  u: {type: analog}\n  x: {type: analog}\n";

    /// An engine without a clock or sockets.
    struct Engine {
        m: Model,
        sh: Mutex<Shared>,
        b: Breaker,
    }

    impl Engine {
        fn new() -> Engine {
            let mut m = Model::load(PLANT).unwrap();
            let sh = crate::bennu::first_shared(&mut m);
            let b = Breaker::default();
            Engine { m, sh, b }
        }

        /// `n` ticks: the model time after them.
        fn ticks(&mut self, n: usize) -> f64 {
            for _ in 0..n {
                if self.b.turn(&self.sh) == Turn::Run {
                    let writes = std::mem::take(&mut lock(&self.sh).queue);
                    self.m.apply_writes(&writes);
                    self.m.step(self.m.dt);
                    self.b.ran(&mut self.m, &self.sh);
                }
            }
            self.m.time
        }

        /// Ask, and where the answer will come.
        fn post(&mut self, ask: Ask) -> mpsc::Receiver<Reply> {
            let (tx, rx) = mpsc::channel();
            self.b.take(ask, tx, &mut self.m, &self.sh);
            rx
        }

        fn ask(&mut self, ask: Ask) -> Result<Json, String> {
            let said = self.post(ask).recv().unwrap()?;
            Ok(serde_json::from_str(&said).unwrap())
        }

        fn write(&self, tag: &str, x: f64) {
            lock(&self.sh).queue.push((tag.into(), Value::Analog(x)));
        }

        fn stopped(&mut self) -> bool {
            self.ask(Ask::Status).unwrap()["why"].is_string()
        }
    }

    fn when(text: &str) -> Ask {
        Ask::Stop {
            when: Some(text.into()),
            layers: Layers::default(),
        }
    }

    fn now() -> Ask {
        Ask::Stop {
            when: None,
            layers: Layers::default(),
        }
    }

    fn step(n: u64) -> Ask {
        Ask::Step(NonZeroU64::new(n).unwrap())
    }

    #[test]
    fn it_stops_after_the_first_step_that_makes_the_condition_true_and_again_only_after_it_was_false(
    ) {
        let mut e = Engine::new();
        assert_eq!(
            e.ask(when("x >= 2 && u == 1")).unwrap()["break"]["true"],
            false
        );
        assert_eq!(e.ticks(20), 2.0);
        assert_eq!(e.m.get("x"), Some(Value::Analog(2.0)));
        let said = e.ask(Ask::Status).unwrap();
        assert_eq!(said["why"], "x >= 2 && u == 1");
        assert_eq!(
            said["tags"],
            json!([["u", "1"], ["x", "2"]]),
            "the state it stopped in"
        );

        e.ask(Ask::Continue).unwrap();
        assert_eq!(e.ticks(4), 4.0, "it stays true");
        e.write("u", -4.0);
        assert_eq!(e.ticks(3), 5.5, "false once");
        e.write("u", 1.0);
        assert!(!e.stopped());
        let at = e.ticks(20);
        assert!(e.stopped() && at < 15.0, "{at}");
        assert_eq!(e.m.get("x"), Some(Value::Analog(2.0)));
    }

    #[test]
    fn a_condition_that_is_true_already_stops_at_once_and_clear_does_not_let_go() {
        let mut e = Engine::new();
        e.ticks(3);
        assert_eq!(e.ask(when("x > 1")).unwrap()["why"], "x > 1");
        assert_eq!(e.ticks(5), 1.5);
        assert_eq!(e.ask(Ask::Clear).unwrap()["break"], Json::Null);
        assert_eq!(e.ticks(5), 1.5);
        e.ask(Ask::Continue).unwrap();
        assert_eq!(e.ticks(5), 4.0);
        let no = e.ask(when("y > 1")).unwrap_err();
        assert!(
            no.starts_with("`y > 1` at column 1: unknown identifier"),
            "{no}"
        );
        assert!(!e.stopped(), "a refused condition changes nothing");
    }

    #[test]
    fn a_step_runs_that_many_steps_and_the_first_takes_the_writes_that_wait() {
        let mut e = Engine::new();
        let no = e.ask(step(1)).unwrap_err();
        assert!(no.starts_with("the plant runs: "), "{no}");
        assert_eq!(e.ask(Ask::Continue).unwrap_err(), no);
        e.ask(when("x == 1")).unwrap();
        e.ask(now()).unwrap();
        for (tag, x) in [("u", 7.0), ("x", 0.0), ("u", 2.0)] {
            e.write(tag, x);
        }
        e.ticks(1);
        assert_eq!(lock(&e.sh).queue.len(), 2, "the last one of each tag");
        let said = e.ask(Ask::Status).unwrap();
        assert_eq!(said["waiting"], json!([["x", "0"], ["u", "2"]]));
        assert_eq!(said["tags"][0], json!(["u", "1"]), "not applied yet");

        let done = e.post(step(3));
        assert_eq!(e.ticks(1), 0.5);
        assert_eq!(
            e.m.get("x"),
            Some(Value::Analog(1.0)),
            "the condition does not end a step"
        );
        assert!(done.try_recv().is_err(), "not done");
        assert_eq!(e.ask(Ask::Status).unwrap()["to_go"], 2);
        let busy = e.ask(step(1)).unwrap_err();
        assert!(
            busy.starts_with("a step is not done yet, 2 to go"),
            "{busy}"
        );
        assert_eq!(e.ticks(9), 1.5);
        let said: Json = serde_json::from_str(&done.recv().unwrap().unwrap()).unwrap();
        assert_eq!(
            (&said["why"], &said["waiting"]),
            (&json!("the steps are done"), &json!([]))
        );
        assert_eq!(said["tags"], json!([["u", "2"], ["x", "3"]]));

        let done = e.post(step(100));
        e.ticks(2);
        e.ask(now()).unwrap();
        let said = done.recv().unwrap().unwrap();
        assert!(
            said.contains("break --now"),
            "who waits for the step hears of its end: {said}"
        );
        assert_eq!(e.ticks(9), 2.5);
    }

    #[test]
    fn a_plant_that_a_rewind_moved_shows_the_state_it_is_in_now() {
        let mut e = Engine::new();
        e.ask(now()).unwrap();
        e.m.step(0.5);
        e.b.ran(&mut e.m, &e.sh);
        let said = e.ask(Ask::Status).unwrap();
        assert_eq!(
            (&said["why"], &said["tags"][1][1]),
            (&json!("it was put back"), &json!("0.5"))
        );
    }

    #[test]
    fn a_plant_with_hardware_is_refused() {
        let hw = "hardware:\n  - {name: d, endpoint: '127.0.0.1:1', points: {a: {address: 0}}}\n";
        let mut e = Engine::new();
        e.m = Model::load(&format!("{PLANT}{hw}")).unwrap();
        assert!(e.ask(when("x > 1")).is_ok(), "`run --no-hardware`");
        e.m.enable_hardware();
        for ask in [now(), Ask::Continue, step(1)] {
            let no = e.ask(ask).unwrap_err();
            assert!(no.starts_with("the plant drives hardware devices"), "{no}");
        }
    }

    #[test]
    fn a_layer_is_read_once_at_the_stop_and_kept() {
        let mut e = Engine::new();
        let layers = Layers {
            fd: vec![format!(
                "tcp://127.0.0.1:{}",
                crate::test_ports::free_port()
            )],
            opc: vec![],
        };
        e.ask(Ask::Stop {
            when: Some("x > 1".into()),
            layers,
        })
        .unwrap();
        e.ticks(5);
        let first = e.b.seen.clone();
        let said = e.ask(Ask::Status).unwrap();
        assert!(said["layers"][0]["error"].is_string(), "{said}");
        e.ask(Ask::Status).unwrap();
        assert!(Arc::ptr_eq(&first, &e.b.seen));
        e.post(step(1));
        e.ticks(1);
        assert!(
            !Arc::ptr_eq(&first, &e.b.seen),
            "the end of a step is another stop"
        );
        assert!(!e.b.seen.at.is_empty());
        e.ask(Ask::Clear).unwrap();
        e.ask(now()).unwrap();
        assert!(e.b.seen.at.is_empty());
    }

    fn rows(t: &str) -> Vec<Vec<&str>> {
        t.lines().map(|l| l.split_whitespace().collect()).collect()
    }

    #[test]
    fn the_table_has_one_row_for_each_tag_of_the_plant_whatever_a_layer_calls_it() {
        let tags = [
            json!(["lock.height", "9.300000000000033"]),
            json!(["gate", "true"]),
        ];
        let rtu = json!({"name": "rtu-1", "values": [
            ["var_I1", "lock.height", "9.3"], ["var_I30001", "lock.height", "9.3000001"],
            ["var_O3", "gate", "true"], ["var_O4", "gate", "false"], ["setpoint", null, "4"],
        ]});
        let opc = json!({"name": "opc", "values": [
            ["rtu-1.lock.height", null, "9.25"], ["gate", null, "BadWaitingForInitialData"], ["rtu-1.status", null, "1"],
        ]});
        let dead = json!({"error": "no answer", "at": "tcp://x:1"});
        let t = table(&tags, &[rtu, dead, opc]);
        let want = [
            vec!["TAG", "MODEL", "rtu-1", "opc"],
            vec![
                "gate",
                "true",
                "var_O3=true",
                "var_O4=false",
                "BadWaitingForInitialData",
            ],
            vec!["lock.height", "9.3", "9.3", "9.25"],
            vec!["rtu-1.status", "-", "-", "1"],
            vec!["setpoint", "-", "4", "-"],
        ];
        assert_eq!(rows(&t), want, "{t}");
        let (head, row) = (t.lines().next().unwrap(), t.lines().nth(2).unwrap());
        assert_eq!(head.find("MODEL"), row.find("9.3"), "{t}");
        assert!(t.lines().all(|l| l == l.trim_end()), "{t}");
    }

    #[test]
    fn values_have_six_digits() {
        let got = [
            "0",
            "-0.1234567",
            "138000.4",
            "1e-9",
            "123456789",
            "true",
            "NaN",
        ]
        .map(short);
        assert_eq!(
            got,
            [
                "0",
                "-0.123457",
                "138000",
                "0.000000001",
                "123457000",
                "true",
                "NaN"
            ]
        );
    }

    #[test]
    fn the_client_says_how_the_plant_is() {
        let runs = json!({"time": 1.5, "break": null});
        assert_eq!(text(&runs), "runs, at 1.500 s\nno condition is set\n");
        let steps = json!({"time": 1.5, "to_go": 3, "break": {"when": "x > 1", "true": true}});
        assert_eq!(
            text(&steps),
            "at 1.500 s, 3 steps to go\nstops when: x > 1 (true now, so it must be false once first)\n"
        );
        let entry = |seq: u64| json!({"seq": seq, "tag": "u", "value": 1.0, "by": "a\u{1b}nn", "via": "modbus", "state": "acked", "reason": ""});
        let rtu = json!({"at": "tcp://a:1", "name": "rtu-1", "values": [], "log": (1..=7).map(entry).collect::<Vec<_>>(),
            "status": {"provider_ok": false, "queued": 2}});
        let stopped = json!({"time": 2.0, "why": "x > 1", "break": {"when": "x > 1", "true": false},
            "waiting": [["u", "1"], ["v", "true"]], "tags": [["x", "2"]],
            "layers": [rtu, {"at": "opc.tcp://b:2", "error": "no answer"}]});
        let said = text(&stopped);
        let want = [
            "stopped at 2.000 s: x > 1",
            "stops when: x > 1",
            "writes that wait for the next step: u=1, v=true",
            "tcp://a:1: rtu-1: the provider does not answer, 2 writes queued",
            "  write 3: u=1.0 by ann over modbus: acked",
        ];
        assert_eq!(said.lines().take(5).collect::<Vec<_>>(), want, "{said}");
        assert!(
            said.contains("write 7: ") && !said.contains("write 2: "),
            "{said}"
        );
        assert!(
            said.contains("opc.tcp://b:2: not read: no answer\nTAG  MODEL  rtu-1\nx    2      -\n"),
            "{said}"
        );
    }

    #[test]
    fn a_bad_line_on_the_socket_is_an_error() {
        let (a, b) = UnixStream::pair().unwrap();
        talk(&b, "x");
        drop(b);
        let said = std::io::read_to_string(a).unwrap();
        assert!(said.starts_with("error: break: "), "{said}");
        assert_eq!(endpoint("tcp://h:1"), Ok("tcp://h:1".into()));
        assert!(endpoint("h:1").is_err());
    }
}
