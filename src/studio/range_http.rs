//! The range routes (`/api/range`), the shared report that the CLI and MCP use, and the in-memory range.
//! Read-only: nothing here opens a socket except `provider_query`, which the `studio range check --server` command calls.

use super::http::{blocking, body, refuse, ApiErr, AppState, Res};
use super::range::{self, Issue, Item, Query, Range, Reach};
use super::range_arm::{round_trip, same, ArmGate, Claim, Outcome};
use super::range_live::{provider_of, RangeHub};
use super::range_test::{ladder, Poll};
use axum::body::Bytes;
use axum::extract::{Path as UrlPath, Query as Params, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The range Studio holds, and the directory it came from (so `reload` can read it again).
#[derive(Default)]
pub struct RangeState {
    dir: Option<PathBuf>,
    cur: Mutex<Option<Arc<Range>>>,
    pub hub: Arc<RangeHub>,
    pub arm: Arc<ArmGate>,
    /// A POSTed range may name loopback addresses (`--range-allow-loopback`): tests and port-forward demos.
    allow_loopback: bool,
}

impl RangeState {
    /// Load `dir` at start. A directory with no usable range is an error: say so before the server starts.
    pub fn open(dir: &Path) -> Result<RangeState, String> {
        let r = range::load(dir);
        if r.nodes.is_empty() {
            let why = r.issues.first().map_or("no hosts", |i| i.msg.as_str());
            return Err(format!("--range {}: {why}", dir.display()));
        }
        Ok(RangeState {
            dir: Some(dir.to_path_buf()),
            cur: Mutex::new(Some(Arc::new(r))),
            ..Default::default()
        })
    }

    /// The same range, where a POSTed range may use loopback addresses.
    pub fn with_loopback(mut self, allow: bool) -> RangeState {
        self.allow_loopback = allow;
        self
    }

    /// The same range with an audit file for the arm gate. Without one nothing can arm.
    pub fn with_audit(mut self, path: PathBuf) -> RangeState {
        self.arm = Arc::new(ArmGate::new(path));
        self
    }

    /// The Connect button and `--range-connect`: start polling the range held now, whichever it is later.
    pub fn connect(self: &Arc<Self>) {
        let range = self.clone();
        self.hub.connect(move || range.get());
    }

    /// Studio stops (SIGINT or SIGTERM): polling ends and the arm record with it.
    pub fn stop(&self) {
        self.hub.disconnect();
        self.arm.disarm("studio stopped");
    }

    /// The same range with another hub (tests give it fake requesters).
    pub fn with_hub(mut self, hub: Arc<RangeHub>) -> RangeState {
        self.hub = hub;
        self
    }

    pub fn get(&self) -> Option<Arc<Range>> {
        self.cur.lock().unwrap().clone()
    }

    fn set(&self, r: Range) -> Arc<Range> {
        // an arm record is for the range it was made on
        self.arm.disarm("the range was replaced");
        let r = Arc::new(r);
        *self.cur.lock().unwrap() = Some(r.clone());
        r
    }
}

/// The hosts Studio is expected to reach: a provider, the field devices and the OPC UA gateways. Other hosts only get counted.
fn reachable(n: &range::RNode) -> bool {
    matches!(
        n.role.as_str(),
        "provider" | "fd-server" | "fd-client" | "opc-gateway"
    )
}

/// The range for the browser: the graph of the providers and field devices, and the health of each (`unreachable` until
/// Connect). `hidden` counts the other hosts of the topology.
pub fn view(r: &Range, hub: &RangeHub) -> Value {
    let (shown, other): (Vec<_>, Vec<_>) = r.nodes.iter().partition(|n| reachable(n));
    let has = |h: &str| shown.iter().any(|n| n.host == h);
    let mut v = json!(r);
    v["nodes"] = json!(shown);
    v["edges"] = json!(r
        .edges
        .iter()
        .filter(|e| has(&e.from) && has(&e.to))
        .collect::<Vec<_>>());
    v["health"] = json!(hub
        .healths(r)
        .into_iter()
        .filter(|(h, _)| has(h))
        .collect::<BTreeMap<_, _>>());
    v["hidden"] = json!(other.len());
    v["connected"] = json!(hub.connected());
    v
}

/// What `studio range check`, the `range_sync` MCP tool and the sync route say: the issues of the ingest and the
/// drift items. Without a provider query only the endpoint drift is known.
#[derive(Serialize)]
pub struct Report<'a> {
    pub issues: &'a [Issue],
    pub items: Vec<Item>,
    pub error: bool,
}

pub fn report<'a>(r: &'a Range, provider: Option<&Query>) -> Report<'a> {
    let items = match provider {
        Some(q) => r.sync(q),
        None => r.endpoint_diff(),
    };
    Report {
        error: r.has_error(&items),
        issues: &r.issues,
        items,
    }
}

impl Report<'_> {
    /// One line per issue and per item, errors first.
    pub fn lines(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .issues
            .iter()
            .map(|i| {
                format!(
                    "{} {}: {}",
                    i.severity,
                    i.host.as_deref().unwrap_or("range"),
                    i.msg
                )
            })
            .collect();
        out.extend(self.items.iter().map(|i| {
            let host = if i.host.is_empty() { "range" } else { &i.host };
            let tag = if i.tag.is_empty() {
                String::new()
            } else {
                format!(" {}", i.tag)
            };
            format!(
                "{} {host} {}{tag}: expected {}, got {}",
                i.severity, i.kind, i.expected, i.actual
            )
        }));
        out.sort_by_key(|l| !l.starts_with("error"));
        out
    }
}

/// The tags the provider at `server` serves (`QUERY=`). It cannot say which are writable.
pub fn provider_query(server: &str, timeout_ms: i32) -> Result<Query, String> {
    let mut req = crate::transport::requester(server, timeout_ms)?;
    let reply = crate::probe::ask(&mut *req, b"QUERY=")?;
    Ok(Query {
        tags: crate::probe::tag_list(&reply)?.into_iter().collect(),
    })
}

/// `ferrofire studio range check`: print the report; true when it holds an error.
pub fn check_dir(
    dir: &Path,
    server: Option<&str>,
    out: &mut dyn std::io::Write,
) -> Result<bool, String> {
    let r = range::load(dir);
    let q = server.map(|s| provider_query(s, 2000)).transpose()?;
    let rep = report(&r, q.as_ref());
    for l in rep.lines() {
        writeln!(out, "{l}").map_err(|e| e.to_string())?;
    }
    Ok(rep.error)
}

// ---- routes ----------------------------------------------------------------------------------------------------

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/range", get(get_range).post(post_range))
        .route("/api/range/reload", post(reload))
        .route("/api/range/connect", post(connect))
        .route("/api/range/disconnect", post(disconnect))
        .route("/api/range/events", get(events))
        .route("/api/range/history", get(history))
        .route("/api/range/sync", get(sync))
        .route("/api/range/{host}/test", post(test_node))
        .route("/api/range/arm", get(arm_status).post(arm).delete(disarm))
        .route("/api/range/audit", get(audit))
        .route("/api/range/{host}/test/write", post(test_write))
}

fn no_range() -> ApiErr {
    refuse(
        StatusCode::NOT_FOUND,
        "no range: start studio with --range <dir>, or POST /api/range",
    )
}

/// Start polling. No socket opens before this, and none opens while no page listens to `/api/events`.
async fn connect(State(st): State<AppState>) -> Res {
    st.range.get().ok_or_else(no_range)?;
    st.range.connect();
    Ok(Json(json!({ "connected": true })))
}

async fn disconnect(State(st): State<AppState>) -> Res {
    st.range.hub.disconnect();
    Ok(Json(json!({ "connected": false })))
}

#[derive(Deserialize, JsonSchema)]
pub(crate) struct Since {
    /// Only events with a number `n` above this one (default 0)
    #[serde(default)]
    pub since: u64,
}

/// The events route and the `range_events` MCP tool answer this.
pub(crate) fn events_after(hub: &RangeHub, since: u64) -> Value {
    let (events, last) = hub.events_since(since);
    json!({ "events": events, "values": hub.values(), "last": last })
}

/// What a page needs after a reload: the logged events after `since`, the last values and the last event number.
async fn events(State(st): State<AppState>, Params(q): Params<Since>) -> Res {
    st.range.get().ok_or_else(no_range)?;
    Ok(Json(events_after(&st.range.hub, q.since)))
}

/// The last 120 s of each tag for the impact plot: `series` maps a tag to `[unix ms, value]` points, `now_ms` is the server clock.
async fn history(State(st): State<AppState>) -> Res {
    st.range.get().ok_or_else(no_range)?;
    let (series, now_ms) = st.range.hub.history();
    Ok(Json(json!({ "series": series, "now_ms": now_ms })))
}

async fn get_range(State(st): State<AppState>) -> Res {
    match st.range.get() {
        Some(r) => Ok(Json(view(&r, &st.range.hub))),
        None => Err(refuse(
            StatusCode::NOT_FOUND,
            "no range: start studio with --range <dir>, or POST /api/range",
        )),
    }
}

#[derive(Deserialize)]
struct Ingest {
    scenario: String,
    topology: String,
    #[serde(default)]
    configs: BTreeMap<String, String>,
    #[serde(default)]
    reach: Reach,
}

/// Keep `r` as the range, unless it has no hosts: then 422 with its issues.
fn keep(st: &AppState, r: Range) -> Res {
    if r.nodes.is_empty() {
        return Err(ApiErr(
            StatusCode::UNPROCESSABLE_ENTITY,
            json!({ "error": "the range has no hosts", "issues": r.issues }),
        ));
    }
    Ok(Json(view(&st.range.set(r), &st.range.hub)))
}

async fn post_range(State(st): State<AppState>, b: Bytes) -> Res {
    let i: Ingest = body(&b)?;
    let lo = st.range.allow_loopback;
    let r =
        blocking(move || range::load_posted(&i.scenario, &i.topology, &i.configs, &i.reach, lo))
            .await?;
    keep(&st, r)
}

async fn reload(State(st): State<AppState>) -> Res {
    let Some(dir) = st.range.dir.clone() else {
        return Err(refuse(
            StatusCode::NOT_FOUND,
            "no range directory: studio was not started with --range <dir>",
        ));
    };
    let r = blocking(move || range::load(&dir)).await?;
    keep(&st, r)
}

/// The sync diff for all nodes, grouped by severity. With Studio connected it asks the provider (`QUERY=`) for its tags;
/// without that, or when the provider does not answer, only the endpoint drift is known and `live` is false.
async fn sync(State(st): State<AppState>) -> Res {
    let r = st.range.get().ok_or_else(no_range)?;
    let hub = st.range.hub.clone();
    let asked = r.clone();
    let q = blocking(move || hub.connected().then(|| provider_tags(&hub, &asked))).await?;
    let (q, why) = match q {
        None => (None, None),
        Some(Ok(q)) => (Some(q), None),
        Some(Err(e)) => (None, Some(e)),
    };
    let rep = report(&r, q.as_ref());
    let mut groups = json!({ "error": [], "warn": [], "info": [] });
    for i in &rep.items {
        groups[i.severity].as_array_mut().unwrap().push(json!(i));
    }
    Ok(Json(json!({
        "live": q.is_some(), "provider_error": why, "error": rep.error, "issues": rep.issues, "groups": groups,
    })))
}

/// The tags of the provider the range names, over the hub's guarded requester.
fn provider_tags(hub: &RangeHub, r: &Range) -> Result<Query, String> {
    let (_, rep) = provider_of(r).ok_or("the range has no provider")?;
    Ok(Query {
        tags: hub.query_tags(r, rep)?.into_iter().collect(),
    })
}

/// The read-only ladder for one node, as the route and the `range_test` MCP tool answer it. 404 for a host the range
/// lacks, 409 before Connect: both before any socket.
pub fn test_host(
    hub: &RangeHub,
    r: &Range,
    host: &str,
    poll: Poll,
) -> Result<Value, (StatusCode, &'static str)> {
    if !r.nodes.iter().any(|n| n.host == host) {
        return Err((StatusCode::NOT_FOUND, "the range has no such host"));
    }
    if !hub.connected() {
        return Err((
            StatusCode::CONFLICT,
            "Studio opens no socket before Connect: press Connect first",
        ));
    }
    let steps = ladder(hub, r, host, poll).unwrap_or_default();
    let ok = steps.iter().all(|s| s.ok);
    Ok(json!({ "host": host, "ok": ok, "steps": steps }))
}

#[derive(Deserialize)]
struct TestReq {
    /// Also poll the protocol ports as a master
    #[serde(default)]
    poll: bool,
    /// With `poll`: the IEC 104 ports too
    #[serde(default)]
    iec104: bool,
}

async fn test_node(
    State(st): State<AppState>,
    UrlPath(host): UrlPath<String>,
    Params(q): Params<TestReq>,
) -> Res {
    let r = st.range.get().ok_or_else(no_range)?;
    let hub = st.range.hub.clone();
    let poll = match (q.poll, q.iec104) {
        (false, _) => Poll::Off,
        (true, false) => Poll::On,
        (true, true) => Poll::Iec104,
    };
    let v = blocking(move || test_host(&hub, &r, &host, poll)).await?;
    v.map(Json).map_err(|(s, e)| refuse(s, e))
}

#[derive(Deserialize)]
struct ArmReq {
    #[serde(default)]
    minutes: u64,
    /// The name of the range, typed by the person.
    #[serde(default)]
    ack: String,
    #[serde(default)]
    hosts: Vec<String>,
}

/// Arm the same-value test for at most 15 minutes, for the named hosts. 422 says why not.
async fn arm(State(st): State<AppState>, b: Bytes) -> Res {
    let r = st.range.get().ok_or_else(no_range)?;
    let a: ArmReq = body(&b)?;
    let now = st.range.hub.now_ms();
    let armed = (st.range.arm.arm(now, &r, a.minutes, &a.ack, &a.hosts))
        .map_err(|e| refuse(StatusCode::UNPROCESSABLE_ENTITY, &e))?;
    Ok(Json(
        json!({ "armed": true, "hosts": armed.hosts, "until_ms": armed.until_ms, "minutes": a.minutes }),
    ))
}

/// Whether Studio is armed, for which hosts and until when, and the clock the times are on: a page that reloads, or whose
/// arm ran out, shows the truth of the server.
async fn arm_status(State(st): State<AppState>) -> Res {
    let now = st.range.hub.now_ms();
    let a = st.range.arm.status(now);
    Ok(Json(json!({
        "armed": a.is_some(),
        "hosts": a.as_ref().map_or(vec![], |a| a.hosts.clone()),
        "expires_ms": a.map(|a| a.until_ms),
        "now_ms": now,
    })))
}

async fn disarm(State(st): State<AppState>) -> Res {
    st.range.arm.disarm("explicit");
    Ok(Json(json!({ "armed": false })))
}

async fn audit(State(st): State<AppState>) -> Res {
    Ok(Json(json!({ "lines": st.range.arm.tail() })))
}

#[derive(Deserialize)]
struct WriteReq {
    #[serde(default)]
    tag: String,
}

/// The same-value round trip, the only write Studio can send: READ v0, WRITE tag=v0, READ again. It needs an arm record
/// that names the host (403 otherwise), and it goes only to the provider of the range. Every answer has an audit line.
/// `ok` says the provider acked the write and the value reads the same. An ack means queued: the answer has `proves: "ack"`,
/// because the provider applies the queue at its next tick, so the second read cannot show an applied write.
async fn test_write(State(st): State<AppState>, UrlPath(host): UrlPath<String>, b: Bytes) -> Res {
    let r = st.range.get().ok_or_else(no_range)?;
    let w: WriteReq = body(&b)?;
    let (hub, gate) = (&st.range.hub, &st.range.arm);
    check_write_gate(&st, &host, &w.tag)?;
    let claim = claim_tag(&st, &w.tag)?;
    let (h, rr, ho, tag) = (hub.clone(), r.clone(), host.clone(), w.tag.clone());
    let g = st.range.arm.clone();
    // The claim moves into the blocking task: a client that leaves does not free the tag while the test still runs.
    let out = blocking(move || {
        let _claim = claim;
        round_trip(&h, &g, &rr, &ho, &tag)
    })
    .await?;
    let server = provider_of(&r).map_or("", |p| p.1);
    let (points, result) = audit_of(&out, &w.tag);
    let _ = gate.audit("studio", server, &points, &result);
    match out {
        Outcome::Refused(e) => Err(refuse(StatusCode::UNPROCESSABLE_ENTITY, &e)),
        Outcome::Failed(e) => Err(refuse(StatusCode::BAD_GATEWAY, &e)),
        Outcome::Done { before, after } => Ok(Json(
            json!({ "host": host, "tag": w.tag, "ok": same(&before, &after), "before": before, "after": after, "proves": "ack" }),
        )),
    }
}

/// Claim `tag` for this test. 409, with an audit line, when a device ledger showed a write to it a moment ago (a person
/// at a terminal may have set a new value, and the test would write the old one back), or when another test of it runs.
fn claim_tag(st: &AppState, tag: &str) -> Result<Claim, ApiErr> {
    let (hub, gate) = (&st.range.hub, &st.range.arm);
    let deny = |why: &str| {
        let _ = gate.audit("studio", "", &[tag.to_string()], &format!("refused: {why}"));
        refuse(StatusCode::CONFLICT, why)
    };
    if hub.written_recently(tag, hub.now_ms()) {
        return Err(deny(
            "the tag was written a moment ago (last 10 s): wait, then test again",
        ));
    }
    gate.claim(tag)
        .ok_or_else(|| deny("another test of this tag is running"))
}

/// Refuse (403, with an audit line) unless Studio is armed for `host`; 409 before Connect.
fn check_write_gate(st: &AppState, host: &str, tag: &str) -> Result<(), ApiErr> {
    let (hub, gate) = (&st.range.hub, &st.range.arm);
    let deny = |why: &str| {
        let _ = gate.audit(
            "studio",
            host,
            std::slice::from_ref(&tag.to_string()),
            &format!("refused: {why}"),
        );
        refuse(StatusCode::FORBIDDEN, why)
    };
    let Some(armed) = gate.status(hub.now_ms()) else {
        return Err(deny("not_armed: arm Studio first (POST /api/range/arm)"));
    };
    if !armed.hosts.contains(&host.to_string()) {
        return Err(deny("the host is outside the arm scope"));
    }
    match hub.connected() {
        true => Ok(()),
        false => Err(refuse(
            StatusCode::CONFLICT,
            "Studio opens no socket before Connect: press Connect first",
        )),
    }
}

/// The audit points and result text of one round trip.
fn audit_of(out: &Outcome, tag: &str) -> (Vec<String>, String) {
    let point = |v: &str| vec![format!("{tag}={v}")];
    match out {
        Outcome::Refused(e) => (vec![tag.to_string()], format!("refused: {e}")),
        Outcome::Failed(e) => (vec![tag.to_string()], format!("failed: {e}")),
        Outcome::Done { before, after } if same(before, after) => (point(before), "ok".to_string()),
        Outcome::Done { before, after } => (
            point(before),
            format!("mismatch: read {before}, then {after}"),
        ),
    }
}
