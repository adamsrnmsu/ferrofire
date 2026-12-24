//! The read-only test ladder of one node (spec 8). Every step that has its inputs runs, so one failure does not hide the
//! next one; a step that lacks an input says why it did not run. Nothing here writes: `reach` connects and sends
//! nothing (never to an IEC 104 port, see `reach`), the next steps are `QUERY=`, `READ=` and `STATUS`, and the `poll`
//! steps (asked for by name) read each protocol port as a master (`range_poll`).

use super::range::{NodeConfig, RNode, Range};
use super::range_live::{provider_ok, read_values, RangeHub};
use super::range_poll::{self, Addr, Got, Server, Why};
use crate::model::Kind;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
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
    /// `reach`, `query`, `read_all`, `control` or `poll`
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

/// Which protocol ports the ladder reads as a master.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Poll {
    Off,
    /// DNP3 and BACnet
    On,
    /// IEC 104 too: its STARTDT ends the periodic reports of the master that is connected, until that one connects again.
    Iec104,
}

impl Poll {
    fn takes(self, proto: &str) -> bool {
        match self {
            Poll::Off => false,
            Poll::On => !is_iec104(proto),
            Poll::Iec104 => true,
        }
    }
}

/// Both scenario keys of IEC 104.
fn is_iec104(proto: &str) -> bool {
    matches!(proto, "iec104" | "iec60870-5-104")
}

/// Run the ladder for `host`; `None` when the range has no such host (no socket is touched). `poll` adds one step for each
/// endpoint it takes: a master session can cost another master its own, so only a person asks for it.
pub fn ladder(hub: &RangeHub, r: &Range, host: &str, poll: Poll) -> Option<Vec<Step>> {
    let n = r.nodes.iter().find(|n| n.host == host)?;
    let reach = reach(hub, r, n);
    let down: BTreeSet<String> = (reach.endpoints.iter())
        .filter(|h| h.status != "ok")
        .map(|h| h.endpoint.clone())
        .collect();
    let mut out = vec![reach];
    if out[0].kind == Some("no_endpoint") {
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
    for (proto, ep) in e.protocols.iter().filter(|p| poll.takes(&p.0)) {
        out.extend(poll_step(hub, r, n, proto, ep, down.contains(ep)));
    }
    Some(out)
}

const TITLE_REACH: &str = "Studio reaches the device";

/// A TCP connect to the provider, the control port and each protocol port of the node, one result for each.
fn reach(hub: &RangeHub, r: &Range, n: &RNode) -> Step {
    let e = &n.endpoints;
    let eps: Vec<&str> = (e.rep.iter().chain(&e.control))
        .map(String::as_str)
        // BACnet is UDP: a TCP connect says nothing about it. On IEC 104 even a connect that sends nothing takes the
        // periodic report away from the connected master (`fd::proto::iec104`, `Session`): only its poll connects.
        .chain(
            (e.protocols
                .iter()
                .filter(|p| p.0 != "bacnet" && !is_iec104(&p.0)))
            .map(|p| p.1.as_str()),
        )
        .collect();
    let (s, t0) = (Step::new("reach", TITLE_REACH, None), Instant::now());
    if eps.is_empty() && !e.protocols.is_empty() {
        return s.skip("BACnet and IEC 104 ports are asked only by their poll");
    }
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

/// How a protocol is polled: the step title and the server element of its points. `None`: Studio does not poll it.
fn master_of(proto: &str) -> Option<(&'static str, &'static str)> {
    match proto {
        "dnp3" => Some(("DNP3 master poll", "dnp3-server")),
        "iec104" | "iec60870-5-104" => Some(("IEC 104 master poll", "iec60870-5-104-server")),
        "bacnet" => Some(("BACnet master poll", "bacnet-server")),
        _ => None,
    }
}

/// One master session with the endpoint of one protocol.
fn exchange(at: std::net::SocketAddr, server: &Server) -> Result<(Got, Why), String> {
    let quiet = |got| (got, Why::new());
    match server.element.as_str() {
        #[cfg(feature = "proto-dnp3")]
        "dnp3-server" => range_poll::dnp3(at, server.link)
            .or_else(|e| {
                // a one-master outstation may still be closing the connection of the `reach` step
                if e != range_poll::CLOSED {
                    return Err(e);
                }
                std::thread::sleep(std::time::Duration::from_millis(200));
                range_poll::dnp3(at, server.link)
            })
            .map(quiet),
        #[cfg(feature = "proto-iec104")]
        "iec60870-5-104-server" => range_poll::iec104(at).map(quiet),
        "bacnet-server" => range_poll::bacnet(at, &server.points),
        _ => Err("this build has no master for the protocol".into()),
    }
}

/// The values the device holds, from its control port; empty when there is none or it does not answer.
fn held(hub: &RangeHub, r: &Range, n: &RNode, server: &Server) -> BTreeMap<String, f64> {
    let tags: BTreeSet<&String> = server.points.iter().map(|p| &p.1).collect();
    let tags: Vec<String> = tags.into_iter().cloned().collect();
    (n.endpoints.control.as_deref())
        .and_then(|ep| hub.open(r, ep).ok())
        .and_then(|mut q| read_values(&mut *q, &tags).ok())
        .map(|v| v.0)
        .unwrap_or_default()
}

/// Read every point of the server element of `proto` as a master, and compare each with the control port.
fn poll_step(
    hub: &RangeHub,
    r: &Range,
    n: &RNode,
    proto: &str,
    ep: &str,
    down: bool,
) -> Option<Step> {
    let (title, element) = master_of(proto)?;
    let s = Step::new("poll", title, Some(ep));
    let servers = n.config.as_ref().map_or(&[][..], |c| &c.servers[..]);
    let Some(server) = servers
        .iter()
        .find(|s| s.element == element && !s.points.is_empty())
    else {
        return Some(s.skip(&format!(
            "it needs the points of <{element}> in the config.xml"
        )));
    };
    if down {
        return Some(s.skip(NO_CONNECT));
    }
    let (t0, before) = (Instant::now(), held(hub, r, n, server));
    let got = (hub.master_slot(r, ep)).and_then(|(at, _slot)| exchange(at, server));
    Some(match got {
        Ok(got) => compare(s, t0, server, &got, &before, &held(hub, r, n, server)),
        Err(e) => {
            let k = net_kind(&e).unwrap_or("poll_error");
            s.fail(t0, k, e)
        }
    })
}

/// True when `x`, as the protocol sent it, is the value the device held before or after the poll, or lies between: the
/// process moves while Studio reads. The slack is that of a 32-bit float and of the six decimals of the control port.
/// ponytail: the outstation takes new values at its own cycle, so a fast signal can still read as bad; run it again.
fn agrees(x: f64, a: f64, b: f64) -> bool {
    let slack = 1e-6 + x.abs() * 2e-7;
    x >= a.min(b) - slack && x <= a.max(b) + slack
}

/// The point as the config names it, such as `var_x (binary-input 2)`.
fn name((kind, output, addr): Addr, tag: &str) -> String {
    let kind = match kind {
        Kind::Binary => "binary",
        Kind::Analog => "analog",
    };
    let side = if output { "output" } else { "input" };
    format!("{tag} ({kind}-{side} {addr})")
}

/// One result for each point: ok, bad (not the value the device holds) or missing (the master did not get it).
fn compare(
    s: Step,
    t0: Instant,
    server: &Server,
    (got, why): &(Got, Why),
    before: &BTreeMap<String, f64>,
    after: &BTreeMap<String, f64>,
) -> Step {
    let (mut items, mut missing, mut unchecked) = (vec![], 0, 0);
    for (addr, tag) in &server.points {
        let error = match (got.get(addr), before.get(tag), after.get(tag)) {
            (None, ..) => {
                missing += 1;
                let why = why.get(addr).map(String::as_str);
                format!(
                    "missing: {}",
                    why.unwrap_or("the device did not send this point")
                )
            }
            (Some(&x), Some(&a), Some(&b)) if !agrees(x, a, b) => {
                format!("bad: the master read {x}, the control port says {b}")
            }
            (Some(_), a, b) => {
                unchecked += usize::from(a.is_none() || b.is_none());
                continue;
            }
        };
        items.push(Bad {
            tag: name(*addr, tag),
            error,
        });
    }
    let (total, bad) = (server.points.len(), items.len() - missing);
    let mut text = format!(
        "{} of {total} points ok, {bad} bad, {missing} missing",
        total - items.len()
    );
    if unchecked > 0 {
        text += &format!("; {unchecked} with no control port value to compare");
    }
    if items.is_empty() {
        return s.pass(t0, text);
    }
    let kind = if missing > 0 {
        "poll_missing"
    } else {
        "poll_bad"
    };
    let mut f = s.fail(t0, kind, text);
    f.items = items;
    f
}
