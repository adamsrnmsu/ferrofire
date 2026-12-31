//! The range routes (`/api/range`), the shared report that the CLI and MCP use, and the in-memory range.
//! Apart from the hub, only `provider_query` opens a socket here (`studio range check --server`). The routes that write
//! (a value for a tag, the same-value test, the config push and its undo) need an arm record.

use super::http::{blocking, body, refuse, ApiErr, AppState, Res};
use super::range::{self, Issue, Item, NodeConfig, Query, RNode, Range, Reach};
use super::range_arm::{send, ArmGate, Armed, Claim, Outcome};
use super::range_live::{provider_of, RangeHub, Sent, IN_FLIGHT};
use super::range_push::{self, Target, Undos};
use super::range_test::{ladder, Poll};
use super::range_values;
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
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};

/// The range Studio holds, and the directory it came from (so `reload` can read it again).
#[derive(Default)]
pub struct RangeState {
    /// The directory of `--range`: it stays in the list of ranges after another one is opened.
    start: Option<PathBuf>,
    dir: Mutex<Option<PathBuf>>,
    /// The range, and its id: a new one each time a range is loaded, so an arm request names the range that was checked.
    cur: Mutex<Option<(u64, Arc<Range>)>>,
    pub hub: Arc<RangeHub>,
    pub arm: Arc<ArmGate>,
    /// What this Studio run pushed and can undo, by host.
    undo: Arc<Undos>,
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
            start: Some(dir.to_path_buf()),
            dir: Mutex::new(Some(dir.to_path_buf())),
            cur: Mutex::new(Some((new_id(), Arc::new(r)))),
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
        self.cur.lock().unwrap().as_ref().map(|(_, r)| r.clone())
    }

    /// What the browser and the MCP tool get: `view`, with the id of the range.
    pub fn shown(&self) -> Option<Value> {
        let (id, r) = self.cur.lock().unwrap().clone()?;
        let mut v = view(&r, &self.hub);
        v["id"] = json!(id);
        Some(v)
    }

    /// The directories that hold a range with hosts: each folder in `base`, and the one of `--range`.
    fn found(&self, base: &Path) -> Vec<(String, Range)> {
        let entries = std::fs::read_dir(base).into_iter().flatten().flatten();
        let mut dirs: Vec<PathBuf> = entries.map(|e| e.path()).filter(|p| p.is_dir()).collect();
        dirs.extend(self.start.clone());
        dirs.sort();
        dirs.dedup();
        let all = dirs
            .into_iter()
            .map(|d| (d.display().to_string(), range::load(&d)));
        all.filter(|(_, r)| !r.nodes.is_empty()).collect()
    }

    fn set(&self, r: Range) {
        // an arm record is for the range it was made on; `arm_as` holds the same lock, so none slips in between
        let mut cur = self.cur.lock().unwrap();
        self.arm.disarm("the range was replaced");
        *cur = Some((new_id(), Arc::new(r)));
    }

    /// Arm the range with this id. It must still be the one that Studio holds: the check of the page was for that one.
    fn arm_as(&self, a: &ArmReq) -> Result<Armed, ApiErr> {
        let cur = self.cur.lock().unwrap();
        let (id, r) = cur.as_ref().ok_or_else(no_range)?;
        if a.range_id != *id {
            let why = "the range was replaced since the check: load it again, then arm";
            let _ = self
                .arm
                .audit("studio", &r.name, &a.hosts, &format!("arm refused: {why}"));
            return Err(refuse(StatusCode::CONFLICT, why));
        }
        (self
            .arm
            .arm(self.hub.now_ms(), r, a.minutes, &a.ack, &a.hosts))
        .map_err(|e| refuse(StatusCode::UNPROCESSABLE_ENTITY, &e))
    }
}

/// Starts at the clock, so an id of an earlier Studio process does not come back.
fn new_id() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = std::time::UNIX_EPOCH.elapsed().map_or(1, |d| d.as_millis()) as u64;
    LAST.fetch_max(now, SeqCst);
    LAST.fetch_add(1, SeqCst)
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
fn view(r: &Range, hub: &RangeHub) -> Value {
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
    v["push_hosts"] = json!(r.push.keys().collect::<Vec<_>>());
    v["writable"] = json!(shown
        .iter()
        .map(|n| (&n.host, range_values::sendable(r, n)))
        .map(|(h, t)| (h, t.into_iter().map(takes).collect::<BTreeMap<_, _>>()))
        .collect::<BTreeMap<_, _>>());
    v["routes"] = json!(r.routes.iter().map(|w| route(r, w)).collect::<Vec<_>>());
    v["connected"] = json!(hub.connected());
    v
}

/// A tag that takes a value, for the browser. A limit that nobody gives is null.
fn takes((tag, (spec, from)): (String, range_values::Takes)) -> (String, Value) {
    let yes_no = spec.kind == crate::model::Kind::Binary;
    let v = json!({ "yes_no": yes_no, "min": spec.min, "max": spec.max, "from": from });
    (tag, v)
}

/// The RTU and the provider tag that a write to a gateway tag ends up in.
fn route(r: &Range, w: &range::Route) -> Value {
    let tag = r.point_of(&w.rtu, &w.point).unwrap_or(&w.point);
    json!({ "gateway": w.gateway, "tag": w.tag, "host": w.rtu, "to": tag })
}

/// What `studio range check`, the `range_sync` MCP tool and the sync route say: the issues of the ingest, the drift items
/// and what the value rules find. Without a provider query only the endpoint drift is known.
#[derive(Serialize)]
pub struct Report {
    pub issues: Vec<Issue>,
    pub items: Vec<Item>,
    pub error: bool,
}

/// `warnings`: with the warnings of the value rules.
pub fn report(r: &Range, provider: Option<&Query>, warnings: bool) -> Report {
    let mut items = match provider {
        Some(q) => r.sync(q),
        None => r.endpoint_diff(),
    };
    let values = range_values::values(r).into_iter();
    items.extend(values.filter(|i| warnings || i.severity == "error"));
    Report {
        error: r.has_error(&items),
        issues: [&r.issues[..], &range_values::notes(r)].concat(),
        items,
    }
}

impl Report {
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
    warnings: bool,
    out: &mut dyn std::io::Write,
) -> Result<bool, String> {
    let r = range::load(dir);
    let q = server.map(|s| provider_query(s, 2000)).transpose()?;
    let rep = report(&r, q.as_ref(), warnings);
    for l in rep.lines() {
        writeln!(out, "{l}").map_err(|e| e.to_string())?;
    }
    Ok(rep.error)
}

// ---- routes ----------------------------------------------------------------------------------------------------

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/range", get(get_range).post(post_range))
        .route("/api/range/found", get(found))
        .route("/api/range/open", post(open))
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
        .route("/api/range/{host}/write", post(write_value))
        .route("/api/range/{host}/push", post(push_config))
        .route("/api/range/{host}/push/undo", post(undo_config))
}

fn no_range() -> ApiErr {
    refuse(
        StatusCode::NOT_FOUND,
        "no range: open one in the Range view, or start studio with --range <dir>",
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
    match st.range.shown() {
        Some(v) => Ok(Json(v)),
        None => Err(refuse(
            StatusCode::NOT_FOUND,
            "no range: open one in the Range view, or start studio with --range <dir>",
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
    st.range.set(r);
    st.range.shown().map(Json).ok_or_else(no_range)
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
    let Some(dir) = st.range.dir.lock().unwrap().clone() else {
        return Err(refuse(
            StatusCode::NOT_FOUND,
            "no range directory: open a range first, or start studio with --range <dir>",
        ));
    };
    let r = blocking(move || range::load(&dir)).await?;
    keep(&st, r)
}

/// The ranges a person can open, for the list in the Range view.
async fn found(State(st): State<AppState>) -> Res {
    let (range, base) = (st.range.clone(), st.cfg.dir.clone());
    let cur = st.range.dir.lock().unwrap().clone();
    let cur = cur.map(|d| d.display().to_string());
    let all = blocking(move || range.found(&base)).await?;
    let row = |(d, r): (String, Range)| json!({ "open": Some(&d) == cur.as_ref(), "dir": d, "name": r.name, "hosts": r.nodes.len() });
    Ok(Json(json!({
        "ranges": all.into_iter().map(row).collect::<Vec<_>>(),
        "in": st.cfg.dir.display().to_string(),
    })))
}

#[derive(Deserialize)]
struct OpenReq {
    /// `dir` of an entry of `/api/range/found`
    #[serde(default)]
    dir: String,
}

/// Show another range. Only a directory that `/api/range/found` lists: a request cannot make Studio read any other path.
/// Polling ends, and nothing of the old range stays in the feed.
async fn open(State(st): State<AppState>, b: Bytes) -> Res {
    let o: OpenReq = body(&b)?;
    let (range, base) = (st.range.clone(), st.cfg.dir.clone());
    let all = blocking(move || range.found(&base)).await?;
    let Some((d, r)) = all.into_iter().find(|(d, _)| *d == o.dir) else {
        return Err(refuse(StatusCode::NOT_FOUND, "no range in this folder"));
    };
    st.range.hub.forget();
    *st.range.dir.lock().unwrap() = Some(d.into());
    keep(&st, r)
}

/// Whether a field device runs the config file Studio has for it.
#[derive(Serialize)]
struct Running {
    /// `same`, `different` or `unknown`
    state: &'static str,
    /// why the state is `unknown`
    why: Option<String>,
    file_sha256: Option<String>,
    device_sha256: Option<String>,
    /// where a push writes, when `range.yaml` names a path
    push: Option<Target>,
    /// a push of this Studio run can be undone
    undo: bool,
}

fn running(file: Result<String, String>, device: Result<String, String>) -> Running {
    let (state, why) = match (&file, &device) {
        (Ok(f), Ok(d)) if f == d => ("same", None),
        (Ok(_), Ok(_)) => ("different", None),
        (Err(e), _) | (_, Err(e)) => ("unknown", Some(e.clone())),
    };
    Running {
        state,
        why,
        file_sha256: file.ok(),
        device_sha256: device.ok(),
        push: None,
        undo: false,
    }
}

/// The hash of the config file as it is now. A range with a directory reads it again each time, and a failed read is
/// an error: the held text would say `same` after the file went away.
fn file_sha256(r: &Range, c: &NodeConfig) -> Result<String, String> {
    match &r.dir {
        Some(d) => range::read_small(&d.join(&c.path)).map(|x| crate::watch::hex(x.as_bytes())),
        None => Ok(c.sha256.clone()),
    }
}

/// The hash the running device reports in `STATUS`.
fn device_sha256(hub: &RangeHub, r: &Range, n: &RNode) -> Result<String, String> {
    if !hub.connected() {
        return Err("Studio is not connected".into());
    }
    let ep = n.endpoints.control.as_deref();
    let status = hub.status(r, ep.ok_or("the host has no control endpoint")?)?;
    let sha = status["config_sha256"].as_str();
    let hex = |b: u8| matches!(b, b'0'..=b'9' | b'a'..=b'f');
    sha.filter(|s| s.len() == 64 && s.bytes().all(hex))
        .map(String::from)
        .ok_or_else(|| "the device does not report a config hash".into())
}

/// `Running` for each field device with a config. The devices are asked in parallel: a dead one costs one timeout.
fn running_configs(hub: &RangeHub, r: &Range) -> BTreeMap<String, Running> {
    let fds: Vec<(&RNode, &NodeConfig)> = (r.nodes.iter())
        .filter(|n| matches!(n.role.as_str(), "fd-server" | "fd-client"))
        .filter_map(|n| Some((n, n.config.as_ref()?)))
        .collect();
    let (next, out) = (AtomicUsize::new(0), Mutex::new(BTreeMap::new()));
    std::thread::scope(|s| {
        for _ in 0..IN_FLIGHT.min(fds.len()) {
            s.spawn(|| {
                while let Some((n, c)) = fds.get(next.fetch_add(1, SeqCst)) {
                    let one = running(file_sha256(r, c), device_sha256(hub, r, n));
                    out.lock().unwrap().insert(n.host.clone(), one);
                }
            });
        }
    });
    out.into_inner().unwrap()
}

/// The sync diff for all nodes, grouped by severity. With Studio connected it asks the provider (`QUERY=`) for its tags;
/// without that, or when the provider does not answer, only the endpoint drift is known and `live` is false. `configs`
/// compares the config each field device runs (`STATUS`) with its file.
async fn sync(State(st): State<AppState>) -> Res {
    let r = st.range.get().ok_or_else(no_range)?;
    let (hub, undos) = (st.range.hub.clone(), st.range.undo.clone());
    let asked = r.clone();
    let (q, configs) = blocking(move || {
        let q = hub.connected().then(|| provider_tags(&hub, &asked));
        let mut configs = running_configs(&hub, &asked);
        for (host, c) in &mut configs {
            c.push = asked.push.get(host).map(|p| range_push::target(p));
            c.undo = undos.lock().unwrap().contains_key(host);
        }
        (q, configs)
    })
    .await?;
    let (q, why) = match q {
        None => (None, None),
        Some(Ok(q)) => (Some(q), None),
        Some(Err(e)) => (None, Some(e)),
    };
    let rep = report(&r, q.as_ref(), false);
    let mut groups = json!({ "error": [], "warn": [], "info": [] });
    for i in &rep.items {
        groups[i.severity].as_array_mut().unwrap().push(json!(i));
    }
    Ok(Json(json!({
        "live": q.is_some(), "provider_error": why, "error": rep.error, "issues": rep.issues, "groups": groups,
        "configs": configs,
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
    /// The `id` of the range that the page checked.
    #[serde(default)]
    range_id: u64,
    /// The name of the range, as the button that the person pressed shows it.
    #[serde(default)]
    ack: String,
    #[serde(default)]
    hosts: Vec<String>,
}

/// Arm the writes of Studio for at most 15 minutes, for the named hosts. 422 says why not, 409 that another range is open now.
async fn arm(State(st): State<AppState>, b: Bytes) -> Res {
    let a: ArmReq = body(&b)?;
    let armed = st.range.arm_as(&a)?;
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

#[derive(Deserialize)]
struct ValueReq {
    tag: String,
    /// 1 and 0 for yes and no
    value: f64,
}

/// The same-value round trip: READ v0, WRITE tag=v0, READ again.
async fn test_write(st: State<AppState>, UrlPath(host): UrlPath<String>, b: Bytes) -> Res {
    let w: WriteReq = body(&b)?;
    write_tag(st, host, w.tag, None).await
}

/// Send the value that a person typed for one tag: READ, WRITE, and READ until it shows.
async fn write_value(st: State<AppState>, UrlPath(host): UrlPath<String>, b: Bytes) -> Res {
    let w: ValueReq = body(&b)?;
    write_tag(st, host, w.tag, Some(w.value)).await
}

/// The two writes that Studio sends to a provider. They need an arm record that names the host (403 otherwise), and go only to the
/// provider of the host. Every answer has an audit line, and every write that left the box is in the feed.
/// `ok` says the provider acked the write and the tag reads what was sent. An ack means queued: the provider applies the queue at
/// its next tick, so the read after a same-value write proves no more than the ack. `proves` says so.
async fn write_tag(
    State(st): State<AppState>,
    host: String,
    tag: String,
    value: Option<f64>,
) -> Res {
    let r = st.range.get().ok_or_else(no_range)?;
    check_write_gate(&st, &host, &tag)?;
    let claim = claim_tag(&st, &tag, value.is_some())?;
    let (hub, gate) = (st.range.hub.clone(), st.range.arm.clone());
    // All of it is in the blocking task: a client that leaves does not free the tag while the write still runs, and the
    // audit line and the row in the feed come all the same.
    let out = blocking(move || {
        let _claim = claim;
        let (at_ms, chosen) = (hub.now_ms(), value.is_some());
        let out = send(&hub, &gate, &r, (&host, &tag), value);
        let mut nodes = r.nodes.iter();
        let server = nodes
            .find(|n| n.host == host)
            .and_then(|n| n.endpoints.rep.as_deref());
        let (points, result) = audit_of(&out, &tag, value);
        let _ = gate.audit("studio", server.unwrap_or(""), &points, &result);
        if let Some((value, state, reason)) = fed(&out) {
            let (host, tag) = (host.as_str(), tag.as_str());
            let sent = Sent {
                host,
                tag,
                value,
                state,
                reason,
                at_ms,
            };
            hub.wrote(&r, sent, chosen);
        }
        (host, tag, out)
    })
    .await?;
    match out {
        (_, _, Outcome::Refused(e)) => Err(refuse(StatusCode::UNPROCESSABLE_ENTITY, &e)),
        (_, _, Outcome::Failed { why, .. }) => Err(refuse(StatusCode::BAD_GATEWAY, &why)),
        (host, tag, Outcome::Done(t)) => Ok(Json(json!({
            "host": host, "tag": tag, "ok": t.ok(), "before": t.before, "sent": t.sent, "after": t.after,
            "said": t.said(), "proves": "ack",
        }))),
    }
}

/// The value, the state and the text of a write for the feed. `None` when nothing was sent.
fn fed(out: &Outcome) -> Option<(f64, &'static str, String)> {
    let (sent, state, text) = match out {
        Outcome::Refused(_) => return None,
        Outcome::Failed { state, sent, why } => (sent, *state, why.clone()),
        Outcome::Done(t) => (&t.sent, "acked", t.said()),
    };
    Some((crate::datagram::value(sent)?, state, text))
}

/// Claim `tag` for this write. 409, with an audit line, when another write of it runs. A same-value test (not `chosen`) also waits when a
/// write to the tag was seen a moment ago: a person at a terminal may have set a new value, and the test would write the old one back.
fn claim_tag(st: &AppState, tag: &str, chosen: bool) -> Result<Claim, ApiErr> {
    let (hub, gate) = (&st.range.hub, &st.range.arm);
    let deny = |why: &str| {
        let _ = gate.audit("studio", "", &[tag.to_string()], &format!("refused: {why}"));
        refuse(StatusCode::CONFLICT, why)
    };
    if !chosen && hub.written_recently(tag, hub.now_ms()) {
        return Err(deny(
            "the tag was written a moment ago (last 10 s): wait, then test again",
        ));
    }
    gate.claim(tag)
        .ok_or_else(|| deny("another write of this tag is running"))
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

#[derive(Deserialize)]
struct PushReq {
    /// SHA-256 of the file as the person saw it
    #[serde(default)]
    sha256: String,
}

/// Write the host's config file to its push path. Needs an arm record that names the host.
async fn push_config(st: State<AppState>, UrlPath(host): UrlPath<String>, b: Bytes) -> Res {
    change_config(st, host, b, true).await
}

/// Put back the file the last push replaced. Needs an arm record that names the host.
async fn undo_config(st: State<AppState>, UrlPath(host): UrlPath<String>, b: Bytes) -> Res {
    change_config(st, host, b, false).await
}

/// 404 for an unknown host, then the arm gate (403), then Connect (409): each of the last two leaves an audit line.
async fn change_config(State(st): State<AppState>, host: String, b: Bytes, push: bool) -> Res {
    let r = st.range.get().ok_or_else(no_range)?;
    if !r.nodes.iter().any(|n| n.host == host) {
        return Err(refuse(StatusCode::NOT_FOUND, "the range has no such host"));
    }
    check_push_gate(&st, &r, &host)?;
    let sha = match push {
        true => Some(body::<PushReq>(&b)?.sha256),
        false => None,
    };
    let (gate, undos, h) = (st.range.arm.clone(), st.range.undo.clone(), host.clone());
    let done = blocking(move || range_push::run(&r, &gate, &undos, &h, sha.as_deref())).await?;
    let sha256 = done.map_err(|(s, e)| refuse(s, &e))?;
    Ok(Json(json!({ "host": host, "sha256": sha256 })))
}

/// `check_write_gate` for a push or an undo: here the 409 leaves an audit line too.
fn check_push_gate(st: &AppState, r: &Range, host: &str) -> Result<(), ApiErr> {
    let target = (r.push.get(host)).map_or(String::new(), |p| p.display().to_string());
    check_write_gate(st, host, &target).inspect_err(|e| {
        if e.0 == StatusCode::CONFLICT {
            let why = "refused: Studio is not connected";
            let _ = (st.range.arm).audit("studio", host, std::slice::from_ref(&target), why);
        }
    })
}

/// The audit points and result text of one write.
fn audit_of(out: &Outcome, tag: &str, value: Option<f64>) -> (Vec<String>, String) {
    let asked = value.map_or(tag.to_string(), |x| format!("{tag}={x}"));
    match (out, value) {
        (Outcome::Refused(e), _) => (vec![asked], format!("refused: {e}")),
        (Outcome::Failed { why, .. }, _) => (vec![asked], format!("failed: {why}")),
        (Outcome::Done(t), v) => {
            let result = match (t.ok(), v) {
                (true, None) => "ok".to_string(),
                (false, None) => format!("mismatch: read {}, then {}", t.before, t.after),
                (true, Some(_)) => format!("ok: {}", t.said()),
                (false, Some(_)) => format!("not kept: was {}, {}", t.before, t.said()),
            };
            (vec![format!("{tag}={}", t.sent)], result)
        }
    }
}
