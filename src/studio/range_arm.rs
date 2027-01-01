//! The arm gate of the range (spec 8). Studio can write three things to a range, and each needs an arm record: a value that a
//! person typed for one tag (`send`), the value that a tag has already (`send` with no value: a test of the path), and the
//! push of a field device config file to the path that `range.yaml` names, with its undo (`range_push`). A record lasts at
//! most 15 minutes, is for named hosts, and needs the typed range name. It ends on expiry, on `disarm` and when Studio stops.
//! Every arm, disarm, refusal and write adds a line to `range-audit.jsonl`. No MCP tool arms or writes.

use super::range::{NodeConfig, RNode, Range};
use super::range_live::RangeHub;
use super::range_values::sendable;
use crate::probe::{audit_line, write_request};
use crate::pull::{read_chunk, update_msg};
use crate::transport::Requester;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const MAX_MINUTES: u64 = 15;
/// Lines `GET /api/range/audit` returns.
const TAIL: usize = 200;

/// What an arm allows: hosts, until a time of the hub clock (ms).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Armed {
    pub hosts: Vec<String>,
    pub until_ms: u64,
}

#[derive(Default)]
pub struct ArmGate {
    audit: Option<PathBuf>,
    cur: Mutex<Option<Armed>>,
    /// Tags with a write under way.
    busy: Mutex<BTreeSet<String>>,
}

/// The claim of one tag for a write; it ends on drop.
/// It owns the gate, so a write that goes on in a blocking task after its client left still holds the tag.
pub struct Claim(Arc<ArmGate>, String);

impl Drop for Claim {
    fn drop(&mut self) {
        self.0.busy.lock().unwrap().remove(&self.1);
    }
}

impl ArmGate {
    /// A gate that writes its audit lines to `audit`. Without a file nothing can arm.
    pub fn new(audit: PathBuf) -> ArmGate {
        ArmGate {
            audit: Some(audit),
            cur: Mutex::default(),
            busy: Mutex::default(),
        }
    }

    /// Add one audit line. `Err` when it cannot be written.
    pub fn audit(
        &self,
        source: &str,
        server: &str,
        points: &[String],
        result: &str,
    ) -> Result<(), String> {
        let path = self.audit.as_ref().ok_or("Studio has no audit file")?;
        let now = crate::clock::now().as_millis();
        let line =
            json!({ "t_ms": now as u64, "line": audit_line(now, source, server, points, result) });
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        writeln!(f, "{line}").map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Claim `tag` for one write. `None` while another write of the tag runs.
    pub fn claim(self: &Arc<Self>, tag: &str) -> Option<Claim> {
        let fresh = self.busy.lock().unwrap().insert(tag.to_string());
        fresh.then(|| Claim(Arc::clone(self), tag.to_string()))
    }

    /// The last lines of the audit file, oldest first.
    pub fn tail(&self) -> Vec<Value> {
        let text = self
            .audit
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok());
        let lines: Vec<&str> = text.as_deref().unwrap_or("").lines().collect();
        let from = lines.len().saturating_sub(TAIL);
        lines[from..]
            .iter()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }

    /// Arm for `minutes` (1 to 15) on `hosts`, when `ack` is the name of the range. A refusal gets an audit line too.
    pub fn arm(
        &self,
        now_ms: u64,
        r: &Range,
        minutes: u64,
        ack: &str,
        hosts: &[String],
    ) -> Result<Armed, String> {
        let refuse = |why: String| {
            let _ = self.audit("studio", &r.name, hosts, &format!("arm refused: {why}"));
            Err(why)
        };
        if !(1..=MAX_MINUTES).contains(&minutes) {
            return refuse(format!("minutes must be from 1 to {MAX_MINUTES}"));
        }
        if r.name.is_empty() || ack != r.name {
            return refuse(format!("type the name of the range, {}, to arm", r.name));
        }
        if hosts.is_empty() {
            return refuse("name at least one host to arm".into());
        }
        if let Some(h) = hosts
            .iter()
            .find(|h| !r.nodes.iter().any(|n| &n.host == *h))
        {
            return refuse(format!("the range has no host {h}"));
        }
        let armed = Armed {
            hosts: hosts.to_vec(),
            until_ms: now_ms + minutes * 60_000,
        };
        self.audit(
            "studio",
            &r.name,
            hosts,
            &format!("armed for {minutes} min"),
        )
        .map_err(|e| format!("not armed, the audit line failed: {e}"))?;
        *self.cur.lock().unwrap() = Some(armed.clone());
        Ok(armed)
    }

    /// The arm record, unless it ran out (then it ends here, with an audit line).
    pub fn status(&self, now_ms: u64) -> Option<Armed> {
        let a = self.cur.lock().unwrap().clone()?;
        if now_ms < a.until_ms {
            return Some(a);
        }
        self.disarm("expired");
        None
    }

    /// End the arm record. True when there was one.
    pub fn disarm(&self, why: &str) -> bool {
        let Some(a) = self.cur.lock().unwrap().take() else {
            return false;
        };
        let _ = self.audit("studio", "", &a.hosts, &format!("disarmed: {why}"));
        true
    }
}

/// How a write to a tag ended.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// Nothing was sent to the provider.
    Refused(String),
    /// The write left the box and something failed. `state` is the one of the write, as a ledger says it.
    Failed {
        state: &'static str,
        sent: String,
        why: String,
    },
    Done(Took),
}

/// A write that the provider took. The values are as the provider wrote them.
#[derive(Debug, PartialEq)]
pub struct Took {
    pub before: String,
    pub sent: String,
    /// The last read after the write.
    pub after: String,
    /// A read after the write showed the value that was sent.
    pub shown: bool,
    /// A device with logic that writes this tag too.
    pub logic: Option<String>,
}

impl Took {
    /// The tag has the value that was sent.
    pub fn ok(&self) -> bool {
        same(&self.sent, &self.after)
    }

    /// What the reads show, for a person.
    pub fn said(&self) -> String {
        let short = |v: &str| crate::datagram::value(v).map_or(v.into(), |x| x.to_string());
        let (was, sent, now) = (short(&self.before), short(&self.sent), short(&self.after));
        let what = match (self.ok(), self.shown) {
            (true, _) => return format!("was {was}, reads {now} now"),
            (false, true) => format!("it read {sent}, then went back to {now}"),
            (false, false) => format!("the provider took it, but the tag still reads {now}"),
        };
        let why = self.logic.as_ref();
        what + &why.map_or(String::new(), |h| {
            format!(": the logic of {h} sets this tag")
        })
    }
}

/// How long a value that was sent has to show, and the time between two looks.
const SHOWS: Duration = Duration::from_secs(2);
const LOOK: Duration = Duration::from_millis(200);
/// How long it must stay when the logic of a device can set the tag back: longer than the usual scan cycle of 1 s.
const STAYS: Duration = Duration::from_millis(1500);

/// Write `tag` of `host` to its provider: READ, WRITE, READ again. With no `value` it writes the value that it read, so the
/// process does not change. It refuses before any WRITE unless the arm record names the host and is still there, a device of the range writes that tag, the value is in its limits,
/// the provider serves it, and it is a number.
pub fn send(
    hub: &RangeHub,
    gate: &ArmGate,
    r: &Range,
    (host, tag): (&str, &str),
    value: Option<f64>,
) -> Outcome {
    let armed = gate.status(hub.now_ms());
    if !armed
        .as_ref()
        .is_some_and(|a| a.hosts.iter().any(|h| h == host))
    {
        return Outcome::Refused(format!("nothing sent, Studio is not armed for {host}"));
    }
    // the reads before the WRITE can take seconds: a disarm in that time stops it
    let still = || gate.status(hub.now_ms()) == armed;
    match prepare(hub, r, host, tag, value) {
        Ok(_) if !still() => Outcome::Refused("nothing sent, the arm record ended".into()),
        Ok(p) => put(gate, r, tag, value, p).unwrap_or_else(|e| e),
        Err(e) => Outcome::Refused(e),
    }
}

/// The audit line, the WRITE and the reads after it.
fn put(
    gate: &ArmGate,
    r: &Range,
    tag: &str,
    value: Option<f64>,
    (rep, mut q, before): Ready,
) -> Result<Outcome, Outcome> {
    use Outcome::*;
    let sent = value.map_or_else(|| before.clone(), |x| as_read(x, &before));
    let points = [format!("{tag}={sent}")];
    let req = write_request(&points).map_err(Refused)?;
    // the audit line comes first: if it cannot be written, nothing is sent (spec 8: every write has a line)
    let was = value.map_or(String::new(), |_| format!(": was {before}"));
    gate.audit("studio", rep, &points, &format!("write attempt{was}"))
        .map_err(|e| Refused(format!("nothing sent, the audit line failed: {e}")))?;
    let failed = |state, why| Failed {
        state,
        sent: sent.clone(),
        why,
    };
    // from here a WRITE leaves the box, and it is sent once
    let reply = q.call(&req).map_err(|e| failed("no_reply", e))?;
    update_msg(&reply).map_err(|e| failed("rejected", e))?;
    let logic = value.and_then(|_| setter(r, rep, tag));
    let read = match value {
        Some(_) => read_back(&mut *q, tag, &sent, logic.is_some()),
        None => read_raw(&mut *q, tag).map(|v| (v, true)),
    };
    let (after, shown) = read.map_err(|e| failed("acked", e))?;
    Ok(Done(Took {
        before,
        sent,
        after,
        shown,
        logic,
    }))
}

/// `x` in the form that the tag has now: a provider that says `true` gets `true` and not `1`, as from an RTU.
fn as_read(x: f64, before: &str) -> String {
    match (x == 0.0 || x == 1.0, before) {
        (true, "true" | "false") => (x == 1.0).to_string(),
        _ => x.to_string(),
    }
}

/// Read `tag` until it shows `sent` and, with `logic`, for `STAYS` after that. The last value, and whether `sent` was seen.
fn read_back(
    q: &mut dyn Requester,
    tag: &str,
    sent: &str,
    logic: bool,
) -> Result<(String, bool), String> {
    let start = Instant::now();
    let stays = if logic { STAYS } else { Duration::ZERO };
    let mut seen: Option<Instant> = None;
    loop {
        let now = read_raw(q, tag)?;
        let done = match (same(sent, &now), seen) {
            (true, _) => seen.get_or_insert_with(Instant::now).elapsed() >= stays,
            (false, Some(_)) => true,
            (false, None) => start.elapsed() >= SHOWS,
        };
        if done {
            return Ok((now, seen.is_some()));
        }
        std::thread::sleep(LOOK);
    }
}

/// A device of the provider at `rep` whose logic can write `tag`.
fn setter(r: &Range, rep: &str, tag: &str) -> Option<String> {
    let of = |n: &&RNode| {
        let sets = |c: &NodeConfig| c.control_logic && c.outputs.iter().any(|o| o == tag);
        n.endpoints.rep.as_deref() == Some(rep) && n.config.as_ref().is_some_and(sets)
    };
    r.nodes.iter().find(of).map(|n| n.host.clone())
}

/// The provider REP, an open connection to it, and the value the tag has now.
type Ready<'a> = (&'a str, Box<dyn Requester>, String);

/// Every check before a WRITE: the provider REP, an open connection to it, and the number `tag` has now.
fn prepare<'a>(
    hub: &RangeHub,
    r: &'a Range,
    host: &str,
    tag: &str,
    value: Option<f64>,
) -> Result<Ready<'a>, String> {
    let rep = target(r, host, tag, value)?;
    let served = hub.query_tags(r, rep)?;
    if !served.iter().any(|s| s == tag) {
        return Err(format!("the provider does not serve {tag}"));
    }
    let mut q = hub.open(r, rep)?;
    let before = read_raw(&mut *q, tag)?;
    if crate::datagram::value(&before).is_none() {
        return Err(format!("{tag} is {before}, not a number"));
    }
    Ok((rep, q, before))
}

/// The provider REP of `host`, if `tag` is an output of it that takes `value`.
fn target<'a>(r: &'a Range, host: &str, tag: &str, value: Option<f64>) -> Result<&'a str, String> {
    let n = (r.nodes.iter().find(|n| n.host == host)).ok_or("the range has no such host")?;
    let rep = (n.endpoints.rep.as_deref()).ok_or("the range names no provider for this host")?;
    let tags = sendable(r, n);
    let (spec, _) =
        (tags.get(tag)).ok_or_else(|| format!("{host} has no output {tag} that takes a write"))?;
    match value {
        Some(x) if !x.is_finite() => Err(format!("{x} is not a number that can be sent")),
        Some(x) => spec
            .check(tag, crate::model::Value::Analog(x))
            .map(|()| rep),
        None => Ok(rep),
    }
}

/// True when both texts are the same number (`1` and `1.000000` are), to the six decimals that a provider writes.
pub fn same(before: &str, after: &str) -> bool {
    let of = crate::datagram::value;
    of(before)
        .zip(of(after))
        .is_some_and(|(b, a)| (b - a).abs() <= 1e-6 * b.abs().max(1.0))
}

/// The value of `tag` as the provider wrote it (`true`, `1.500000`).
fn read_raw(q: &mut dyn Requester, tag: &str) -> Result<String, String> {
    let msg = read_chunk(q, format!("READ={tag}").as_bytes())?;
    let row = crate::probe::rows_of(&msg)?.into_iter().next();
    row.map(|r| r.value)
        .ok_or_else(|| "the provider sent no value".to_string())
}
