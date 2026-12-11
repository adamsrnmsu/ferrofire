//! The read-only test ladder of one node (spec 8). Every step that has its inputs runs, so one failure does not hide the
//! next one; a step that lacks an input says why it did not run. Nothing here writes: `reach` connects and sends
//! nothing, the rest is `QUERY=`, `READ=` and `STATUS`.

use super::range::{NodeConfig, RNode, Range};
use super::range_live::{provider_ok, read_values, RangeHub};
use serde::Serialize;
use std::collections::BTreeSet;
use std::time::Instant;

/// One tag of a failed read, with the reason.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Bad {
    pub tag: String,
    pub error: String,
}

/// One endpoint of the `reach` step: `ok`, `refused`, `timeout` or `unreachable`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Hop {
    pub endpoint: String,
    pub status: &'static str,
    pub ms: u64,
    pub error: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Step {
    /// `reach`, `query`, `read_all` or `control`
    pub step: &'static str,
    /// `pass`, `fail` or `not_run`
    pub status: &'static str,
    pub title: &'static str,
    pub endpoint: Option<String>,
    pub ms: u64,
    /// One sentence: what was found, or why the step did not run.
    pub summary: String,
    /// Why it failed, as a key of the help texts of the web page.
    pub kind: Option<&'static str>,
    pub items: Vec<Bad>,
    pub endpoints: Vec<Hop>,
    /// The first words of this field, kept for the CLI and older clients: `ok` is `status == "pass"`.
    pub ok: bool,
    pub detail: String,
}

impl Step {
    fn new(step: &'static str, title: &'static str, endpoint: Option<&str>) -> Step {
        Step {
            step,
            status: "not_run",
            title,
            endpoint: endpoint.map(String::from),
            ms: 0,
            summary: String::new(),
            kind: None,
            items: vec![],
            endpoints: vec![],
            ok: false,
            detail: String::new(),
        }
    }

    fn done(mut self, t0: Instant, status: &'static str, text: String) -> Step {
        self.ok = status == "pass";
        self.status = status;
        self.ms = t0.elapsed().as_millis() as u64;
        self.summary = text.clone();
        self.detail = text;
        self
    }

    fn pass(self, t0: Instant, text: String) -> Step {
        self.done(t0, "pass", text)
    }

    fn fail(mut self, t0: Instant, kind: &'static str, text: String) -> Step {
        self.kind = Some(kind);
        self.done(t0, "fail", text)
    }

    fn skip(self, why: &str) -> Step {
        self.done(Instant::now(), "not_run", why.to_string())
    }
}

/// `refused`, `timeout` or `unreachable` for the text of a socket error; `None` when the text is none of them.
fn net_kind(e: &str) -> Option<&'static str> {
    let e = e.to_lowercase();
    match (
        e.contains("refused"),
        e.contains("timed out") || e.contains("timeout"),
    ) {
        (true, _) => Some("refused"),
        (_, true) => Some("timeout"),
        _ => e.contains("unreachable").then_some("unreachable"),
    }
}

/// Run the ladder for `host`; `None` when the range has no such host (no socket is touched).
pub fn ladder(hub: &RangeHub, r: &Range, host: &str) -> Option<Vec<Step>> {
    let n = r.nodes.iter().find(|n| n.host == host)?;
    let reach = reach(hub, r, n);
    let down: BTreeSet<String> = (reach.endpoints.iter())
        .filter(|h| h.status != "ok")
        .map(|h| h.endpoint.clone())
        .collect();
    let mut out = vec![reach];
    if out[0].endpoints.is_empty() {
        return Some(out);
    }
    let e = &n.endpoints;
    if let Some(rep) = e.rep.as_deref() {
        let (q, tags) = query(hub, r, rep, down.contains(rep));
        out.push(q);
        if let Some(c) = &n.config {
            out.push(read_all(hub, r, rep, c, tags.as_deref()));
        }
    }
    if let Some(ep) = &e.control {
        out.push(control(hub, r, ep, down.contains(ep)));
    }
    Some(out)
}

const TITLE_REACH: &str = "Studio reaches the device";

/// A TCP connect to the provider, the control port and each protocol port of the node, one result for each.
fn reach(hub: &RangeHub, r: &Range, n: &RNode) -> Step {
    let e = &n.endpoints;
    let eps: Vec<&str> = (e.rep.iter().chain(&e.control))
        .map(String::as_str)
        .chain(e.protocols.iter().map(|p| p.1.as_str()))
        .collect();
    let (s, t0) = (Step::new("reach", TITLE_REACH, None), Instant::now());
    if eps.is_empty() {
        return s.fail(
            t0,
            "no_endpoint",
            "the range lists no endpoint for this host".into(),
        );
    }
    let hops: Vec<Hop> = eps.iter().map(|ep| hop(hub, r, ep)).collect();
    let bad: Vec<String> = (hops.iter())
        .filter(|h| h.status != "ok")
        .map(|h| format!("{}: {}", h.endpoint, h.error))
        .collect();
    let kind = hops.iter().find(|h| h.status != "ok").map(|h| h.status);
    let mut s = match kind {
        Some(k) => s.fail(t0, kind_key(k), bad.join("; ")),
        None => s.pass(t0, format!("{} endpoints", eps.len())),
    };
    s.endpoints = hops;
    s
}

fn kind_key(status: &str) -> &'static str {
    ["refused", "timeout"]
        .into_iter()
        .find(|k| *k == status)
        .unwrap_or("unreachable")
}

fn hop(hub: &RangeHub, r: &Range, ep: &str) -> Hop {
    let t0 = Instant::now();
    let res = hub.reach(r, ep);
    let status = match &res {
        Ok(()) => "ok",
        Err(e) => net_kind(e).unwrap_or("unreachable"),
    };
    Hop {
        endpoint: ep.into(),
        status,
        ms: t0.elapsed().as_millis() as u64,
        error: res.err().unwrap_or_default(),
    }
}

const NO_CONNECT: &str = "its endpoint did not accept a connection (see the first step)";

/// `QUERY=` the provider: its step, and the tags it serves when it answered.
fn query(hub: &RangeHub, r: &Range, rep: &str, down: bool) -> (Step, Option<Vec<String>>) {
    let s = Step::new("query", "The provider answers QUERY", Some(rep));
    if down {
        return (s.skip(NO_CONNECT), None);
    }
    let t0 = Instant::now();
    match hub.query_tags(r, rep) {
        Ok(t) => (s.pass(t0, format!("{} tags", t.len())), Some(t)),
        Err(e) => {
            let k = net_kind(&e).unwrap_or("query_error");
            (s.fail(t0, k, e), None)
        }
    }
}

/// `READ=` of every tag the device maps. A tag the provider does not serve is missing; one with no number is listed too.
fn read_all(
    hub: &RangeHub,
    r: &Range,
    rep: &str,
    c: &NodeConfig,
    served: Option<&[String]>,
) -> Step {
    let s = Step::new("read_all", "Every configured tag is served", Some(rep));
    let Some(served) = served else {
        return s.skip("it needs the tag list that QUERY gives");
    };
    let t0 = Instant::now();
    let want: BTreeSet<&str> = (c.tags.iter().chain(&c.outputs))
        .map(String::as_str)
        .collect();
    let (have, missing): (Vec<&str>, Vec<&str>) =
        want.iter().partition(|t| served.iter().any(|s| s == *t));
    let have: Vec<String> = have.into_iter().map(String::from).collect();
    let bad = match hub
        .open(r, rep)
        .and_then(|mut q| read_values(&mut *q, &have))
    {
        Ok((_, bad)) => bad,
        Err(e) => {
            let k = net_kind(&e).unwrap_or("query_error");
            return s.fail(t0, k, e);
        }
    };
    let text = format!("{} of {} tags read", have.len() - bad.len(), want.len());
    if missing.is_empty() && bad.is_empty() {
        return s.pass(t0, text);
    }
    let kind = if missing.is_empty() {
        "not_numeric"
    } else {
        "missing_on_provider"
    };
    let mut f = s.fail(t0, kind, text);
    f.detail = detail(&missing, &bad);
    f.items = items(&missing, &bad);
    f
}

/// The older words of a failed read.
fn detail(missing: &[&str], bad: &[String]) -> String {
    let mut parts = vec![];
    if !missing.is_empty() {
        parts.push(format!("missing on the provider: {}", missing.join(", ")));
    }
    if !bad.is_empty() {
        parts.push(format!("not numeric: {}", bad.join(", ")));
    }
    parts.join("; ")
}

fn items(missing: &[&str], bad: &[String]) -> Vec<Bad> {
    let one = |t: &str, e: &str| Bad {
        tag: t.into(),
        error: e.into(),
    };
    let gone = missing
        .iter()
        .map(|t| one(t, "the provider does not serve this tag"));
    gone.chain(bad.iter().map(|t| one(t, "the value is not a number")))
        .collect()
}

/// `STATUS` of the device control port.
fn control(hub: &RangeHub, r: &Range, ep: &str, down: bool) -> Step {
    let s = Step::new("control", "The device reports its status", Some(ep));
    if down {
        return s.skip(NO_CONNECT);
    }
    let t0 = Instant::now();
    match hub.status(r, ep).and_then(|v| provider_ok(&v).map(|_| v)) {
        Ok(v) => s.pass(t0, format!("cycle {}", v["cycle"])),
        Err(e) => {
            let k = net_kind(&e).unwrap_or("status_error");
            s.fail(t0, k, e)
        }
    }
}
