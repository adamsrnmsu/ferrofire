//! The arm gate of the range (spec 8). Studio changes no process value. The one write it can send, the same-value round
//! trip of `range_arm::round_trip`, needs an arm record: at most 15 minutes, for named hosts, after the person typed the
//! range name. The record ends on expiry, on `disarm` and when Studio stops. Every arm, disarm, refusal and write adds a
//! line to `range-audit.jsonl`. No MCP tool arms or writes.

use super::range::Range;
use super::range_live::RangeHub;
use crate::probe::{audit_line, write_request};
use crate::pull::{read_chunk, update_msg};
use crate::transport::Requester;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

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
    /// Tags with a same-value test under way.
    busy: Mutex<BTreeSet<String>>,
}

/// The claim of one tag for a test; it ends on drop.
/// It owns the gate, so a test that goes on in a blocking task after its client left still holds the tag.
pub struct Claim(Arc<ArmGate>, String);

impl Drop for Claim {
    fn drop(&mut self) {
        self.0.busy.lock().unwrap().remove(&self.1);
    }
}

fn unix_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis())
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
        let now = unix_ms();
        let line =
            json!({ "t_ms": now as u64, "line": audit_line(now, source, server, points, result) });
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        writeln!(f, "{line}").map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Claim `tag` for one test. `None` while another test of the tag runs.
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

/// How a same-value test ended.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// Nothing was sent to the provider.
    Refused(String),
    /// The write was sent, or a later request failed.
    Failed(String),
    /// READ before and after, as the provider wrote them.
    Done { before: String, after: String },
}

/// The same-value round trip of `tag` of `host`: READ v0, WRITE tag=v0, READ again, expect v0. The process does not change.
/// It refuses before any WRITE unless the tag is an output of that device, the provider serves it, and v0 is a number.
pub fn round_trip(hub: &RangeHub, gate: &ArmGate, r: &Range, host: &str, tag: &str) -> Outcome {
    use Outcome::*;
    let (rep, mut q, before) = match prepare(hub, r, host, tag) {
        Ok(p) => p,
        Err(e) => return Refused(e),
    };
    let req = match write_request(&[format!("{tag}={before}")]) {
        Ok(r) => r,
        Err(e) => return Refused(e),
    };
    // the audit line comes first: if it cannot be written, nothing is sent (spec 8: every write has a line)
    let points = [format!("{tag}={before}")];
    if let Err(e) = gate.audit("studio", rep, &points, "write attempt") {
        return Refused(format!("nothing sent, the audit line failed: {e}"));
    }
    // from here a WRITE leaves the box, and it is sent once
    let sent = q.call(&req).and_then(|reply| update_msg(&reply));
    if let Err(e) = sent {
        return Failed(e);
    }
    match read_raw(&mut *q, tag) {
        Ok(after) => Done { before, after },
        Err(e) => Failed(e),
    }
}

/// Every check before a WRITE: the provider REP, an open connection to it, and the number `tag` has now.
fn prepare<'a>(
    hub: &RangeHub,
    r: &'a Range,
    host: &str,
    tag: &str,
) -> Result<(&'a str, Box<dyn Requester>, String), String> {
    let rep = target(r, host, tag)?;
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

/// The provider REP of `host`, if `tag` is an output of it.
fn target<'a>(r: &'a Range, host: &str, tag: &str) -> Result<&'a str, String> {
    let n = (r.nodes.iter().find(|n| n.host == host)).ok_or("the range has no such host")?;
    let rep = (n.endpoints.rep.as_deref()).ok_or("the range names no provider for this host")?;
    let output = (n.config.as_ref()).is_some_and(|c| c.outputs.iter().any(|o| o == tag));
    output
        .then_some(rep)
        .ok_or_else(|| format!("{tag} is not an output of {host}"))
}

/// True when both texts are the same number (`1` and `1.000000` are).
pub fn same(before: &str, after: &str) -> bool {
    let (b, a) = (
        crate::datagram::value(before),
        crate::datagram::value(after),
    );
    b.is_some() && b == a
}

/// The value of `tag` as the provider wrote it (`true`, `1.500000`).
fn read_raw(q: &mut dyn Requester, tag: &str) -> Result<String, String> {
    let msg = read_chunk(q, format!("READ={tag}").as_bytes())?;
    let row = crate::probe::rows_of(&msg)?.into_iter().next();
    row.map(|r| r.value)
        .ok_or_else(|| "the provider sent no value".to_string())
}
