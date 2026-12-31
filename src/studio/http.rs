//! The JSON API and the live event stream: a thin adapter over `Workspace` and the actions. Every route passes the
//! Host, Origin and token checks first.

use super::actions::{self, Bases, CaseFormat, LessonError, SimError, SimRequest, Source};
use super::assets::{self, Table};
use super::run::{self, publish_interval, N1Slot, RunError, RunEvent, Runs};
use super::workspace::{
    edit_shared, name_ok, Created, Edited, Event, EventKind, Op, Shared, Workspace, WsError,
};
use crate::bundle::Arch;
use crate::model::diagram::ladder::Program;
use crate::model::diagram::{help, Diagram};
use crate::model::diagram::{layout, tc6};
use crate::model::{Model, Value as MValue};
use crate::power::analyze;
use crate::power::feeder;
use crate::power::fixes;
use crate::power::{cpf, opf, ptdf, sc};
use crate::power::{Power, Snap, Snapshot};
use crate::templates::{self, DataMode, Template};
use axum::body::Bytes;
use axum::extract::{Path, Query, Request, State};
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::sse::{self, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::convert::Infallible;
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio_stream::wrappers::errors::BroadcastStreamRecvError;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::{Stream, StreamExt};

pub struct Config {
    pub dir: PathBuf,
    pub token: Option<String>,
    /// Host header values accepted besides the loopback names; `*` accepts any (a wildcard listen address).
    pub hosts: Vec<String>,
    pub bases: Bases,
}

#[derive(Clone)]
pub struct AppState {
    pub ws: Shared,
    pub runs: Arc<Runs>,
    pub cfg: Arc<Config>,
    pub range: Arc<super::range_http::RangeState>,
    #[cfg(feature = "elastic")]
    pub tutor: Arc<super::tutor::Tutor>,
}

pub fn router(state: AppState) -> Router {
    router_with(state, Router::new())
}

/// The API plus `extra` routes, all behind the same checks.
pub fn router_with(state: AppState, extra: Router) -> Router {
    let api = Router::new();
    #[cfg(feature = "elastic")]
    let api = api
        .route(
            "/api/tutor/key",
            get(tutor_key_get)
                .post(tutor_key_set)
                .delete(tutor_key_clear),
        )
        .route("/api/tutor", post(tutor_ask));
    let api = api
        .route("/", get(root))
        .route("/assets/{file}", get(asset))
        .route("/api/blocks", get(|| async { Json(help::catalog()) }))
        .route("/api/diagrams", get(list).post(create))
        .route("/api/diagrams/{name}", get(read).put(put).delete(remove))
        .route("/api/diagrams/{name}/tags", get(tags))
        .route("/api/diagrams/{name}/feeder", get(feeder_inside))
        .route("/api/diagrams/{name}/programs/{program}", get(program_json))
        .route(
            "/api/diagrams/{name}/programs/{program}/tc6",
            get(tc6_export),
        )
        .route("/api/diagrams/{name}/ops", post(ops))
        .route("/api/diagrams/{name}/validate", post(validate))
        .route("/api/diagrams/{name}/simulate", post(simulate))
        .route("/api/diagrams/{name}/explain", get(explain))
        .route("/api/diagrams/{name}/bundle", post(bundle))
        .route("/api/diagrams/{name}/devices/configs", post(device_configs))
        .route("/api/diagrams/{name}/devices/tags", get(device_tags))
        .route(
            "/api/diagrams/{name}/run",
            get(run_status).post(run_start).delete(run_stop),
        )
        .route("/api/diagrams/{name}/run/writes", post(run_writes))
        .route("/api/diagrams/{name}/run/history", get(run_history))
        .route("/api/diagrams/{name}/run/clock", post(run_clock))
        .route(
            "/api/diagrams/{name}/run/look",
            post(|s, n, b| run_moment(s, n, b, Runs::look)),
        )
        .route(
            "/api/diagrams/{name}/run/back",
            post(|s, n, b| run_moment(s, n, b, Runs::back)),
        )
        .route("/api/diagrams/{name}/run/apply", post(run_apply))
        .route("/api/diagrams/{name}/run/disarm", post(run_disarm))
        .route("/api/diagrams/{name}/analyze/power", post(analyze_power))
        .route("/api/diagrams/{name}/analyze/fixes", post(analyze_fixes))
        .route("/api/diagrams/{name}/analyze/screen", post(analyze_screen))
        .route(
            "/api/diagrams/{name}/analyze/short_circuit",
            post(analyze_short_circuit),
        )
        .route("/api/diagrams/{name}/analyze/pv", post(analyze_pv))
        .route("/api/diagrams/{name}/analyze/qv", post(analyze_qv))
        .route("/api/diagrams/{name}/analyze/opf", post(analyze_opf))
        .route(
            "/api/diagrams/{name}/analyze/sensitivity",
            post(analyze_sensitivity),
        )
        .route(
            "/api/diagrams/{name}/analyze/scenarios",
            post(analyze_scenarios)
                .get(get_scenarios)
                .put(put_scenarios),
        )
        .route("/api/diagrams/{name}/hardware/check", post(hardware_check))
        .route("/api/runs", get(run_list))
        .route("/api/import", post(import))
        .route("/api/templates", get(template_list))
        .route("/api/templates/{template}/new", post(template_new))
        .route("/api/suggest", get(suggest))
        .route("/api/lessons", get(lessons_list))
        .route("/api/lessons/{name}", get(lesson_get))
        .route("/api/lessons/{name}/start", post(lesson_start))
        .route("/api/lessons/{name}/score", post(lesson_score))
        .route(
            "/api/lessons/{name}/steps/{n}/hints/{level}",
            get(lesson_hint),
        )
        .route("/api/lessons/{name}/steps/{n}/check", post(lesson_check))
        .route("/api/lessons/{name}/steps/{n}/show", post(lesson_show))
        .route("/api/lessons/{name}/steps/{n}/reset", post(lesson_reset))
        .route("/api/bundles/{file}", get(download))
        .merge(super::range_http::routes())
        .merge(super::safety::routes())
        .route("/api/events", get(events))
        .fallback(spa)
        .with_state(state.clone());
    api.merge(extra)
        .layer(middleware::from_fn(plain_rejections))
        .layer(middleware::from_fn_with_state(state, guard))
}

/// A path or query the extractors refuse answers as text; give it the `{"error": ...}` shape every other refusal has.
async fn plain_rejections(req: Request, next: Next) -> Response {
    let r = next.run(req).await;
    let text = r
        .headers()
        .get(header::CONTENT_TYPE)
        .is_some_and(|v| v.as_bytes().starts_with(b"text/plain"));
    if !r.status().is_client_error() || !text {
        return r;
    }
    let (parts, b) = r.into_parts();
    let b = axum::body::to_bytes(b, 4096).await.unwrap_or_default();
    refuse(
        parts.status,
        &format!("the request is not valid: {}", String::from_utf8_lossy(&b)),
    )
    .into_response()
}

// ---- checks ----------------------------------------------------------------------------------------------------

pub(super) struct ApiErr(pub(super) StatusCode, pub(super) Value);

impl IntoResponse for ApiErr {
    fn into_response(self) -> Response {
        (self.0, Json(self.1)).into_response()
    }
}

pub(super) fn refuse(code: StatusCode, msg: &str) -> ApiErr {
    ApiErr(code, json!({ "error": msg }))
}

impl From<WsError> for ApiErr {
    fn from(e: WsError) -> ApiErr {
        let code = match &e {
            WsError::BadName(_) | WsError::Invalid(_) => StatusCode::BAD_REQUEST,
            WsError::Layout(_) => StatusCode::UNPROCESSABLE_ENTITY,
            WsError::NotFound(_) | WsError::NoTemplate(_) => StatusCode::NOT_FOUND,
            WsError::Exists(_) | WsError::Conflict { .. } | WsError::RunOnly(_) => {
                StatusCode::CONFLICT
            }
            WsError::Io(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        ApiErr(code, e.json())
    }
}

impl From<LessonError> for ApiErr {
    fn from(e: LessonError) -> ApiErr {
        match e {
            LessonError::NotFound(m) => refuse(StatusCode::NOT_FOUND, &m),
            LessonError::Failed(m) => refuse(StatusCode::UNPROCESSABLE_ENTITY, &m),
            LessonError::Ws(e) => e.into(),
        }
    }
}

/// `localhost`, `127.0.0.1` or `[::1]`, with or without a port.
fn loopback(host: &str) -> bool {
    let name = match host.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or(""),
        None => host.split(':').next().unwrap_or(""),
    };
    matches!(name, "localhost" | "127.0.0.1" | "::1")
}

fn header_str(h: &HeaderMap, name: header::HeaderName) -> Option<&str> {
    h.get(name)?.to_str().ok()
}

fn token_ok(cfg: &Config, req: &Request) -> bool {
    let Some(want) = cfg.token.as_deref() else {
        return true;
    };
    let bearer =
        header_str(req.headers(), header::AUTHORIZATION).and_then(|v| v.strip_prefix("Bearer "));
    // EventSource cannot set headers
    let query = (req.uri().path() == "/api/events")
        .then(|| req.uri().query())
        .flatten()
        .and_then(|q| q.split('&').find_map(|p| p.strip_prefix("token=")))
        .map(percent_decode);
    bearer
        .map(String::from)
        .or(query)
        .is_some_and(|got| same(&got, want))
}

/// Equal strings, compared without stopping at the first difference (only the length can leak).
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

/// `%XX` escapes decoded; a `%` not followed by two hex digits stays as it is.
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |k: usize| b.get(k).and_then(|c| (*c as char).to_digit(16));
        match (b[i], hex(i + 1), hex(i + 2)) {
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 3;
            }
            (c, _, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn api_path(p: &str) -> bool {
    ["/api", "/mcp"]
        .iter()
        .any(|d| p == *d || p.strip_prefix(d).is_some_and(|r| r.starts_with('/')))
}

/// A GET for the editor page or its files: they hold no data, so they need no token (Host and Origin still apply).
fn is_static(method: &Method, path: &str) -> bool {
    *method == Method::GET && !api_path(path)
}

fn check(cfg: &Config, req: &Request) -> Result<(), ApiErr> {
    let host = header_str(req.headers(), header::HOST).unwrap_or("");
    if !(loopback(host) || cfg.hosts.iter().any(|h| h == "*" || h == host)) {
        return Err(refuse(StatusCode::FORBIDDEN, "host not allowed"));
    }
    if let Some(origin) = req.headers().get(header::ORIGIN) {
        let same = origin
            .to_str()
            .ok()
            .and_then(|o| o.split_once("://"))
            .map(|(_, a)| a);
        if same != Some(host) {
            return Err(refuse(StatusCode::FORBIDDEN, "origin not allowed"));
        }
    }
    if !is_static(req.method(), req.uri().path()) && !token_ok(cfg, req) {
        return Err(refuse(
            StatusCode::UNAUTHORIZED,
            "a valid token is required",
        ));
    }
    json_ok(req)
}

/// A write must say it is JSON: that forces a CORS preflight no page can pass.
fn json_ok(req: &Request) -> Result<(), ApiErr> {
    let writes = matches!(*req.method(), Method::POST | Method::PUT | Method::DELETE);
    let json = header_str(req.headers(), header::CONTENT_TYPE).is_some_and(|c| {
        (c.split(';').next().unwrap_or("").trim()).eq_ignore_ascii_case("application/json")
    });
    if writes && !json {
        return Err(refuse(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "send Content-Type: application/json",
        ));
    }
    Ok(())
}

async fn guard(State(st): State<AppState>, req: Request, next: Next) -> Response {
    match check(&st.cfg, &req) {
        Ok(()) => next.run(req).await,
        Err(e) => e.into_response(),
    }
}

// ---- handlers --------------------------------------------------------------------------------------------------

pub(super) type Res = Result<Json<Value>, ApiErr>;

pub(super) fn body<T: DeserializeOwned>(b: &Bytes) -> Result<T, ApiErr> {
    serde_json::from_slice(b).map_err(|e| refuse(StatusCode::BAD_REQUEST, &e.to_string()))
}

fn ok(v: Value) -> Res {
    Ok(Json(v))
}

const CSP: &str = "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; frame-ancestors 'none'; base-uri 'none'; form-action 'self'";

fn page(ct: &'static str, cache: &'static str, body: Vec<u8>) -> Response {
    let h = [
        (header::CONTENT_TYPE, ct),
        (header::CONTENT_SECURITY_POLICY, CSP),
        (header::CACHE_CONTROL, cache),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
    ];
    (h, body).into_response()
}

/// The file at `path` (relative to `dist`) in `table`, or 404. Hashed files under `assets/` never change.
fn serve(table: Table, path: &str) -> Response {
    match assets::get_in(table, path) {
        None => StatusCode::NOT_FOUND.into_response(),
        Some((bytes, ct)) => {
            let cache = if path.starts_with("assets/") {
                "max-age=31536000, immutable"
            } else {
                "no-cache"
            };
            page(ct, cache, bytes.to_vec())
        }
    }
}

const NOTICE: &str = "<!doctype html><title>ferrofire studio</title><p>ferrofire studio is running. This build has no editor (build it with <code>make web</code> first); use the JSON API under /api or the MCP server.</p>";

/// `GET /`: the editor, or a notice when none was embedded.
fn root_from(table: Table) -> Response {
    match serve(table, "index.html") {
        r if r.status() == StatusCode::OK => r,
        _ => page("text/html; charset=utf-8", "no-cache", NOTICE.into()),
    }
}

async fn root() -> Response {
    root_from(assets::ASSETS)
}

async fn asset(Path(file): Path<String>) -> Response {
    serve(assets::ASSETS, &format!("assets/{file}"))
}

/// Any other GET outside `/api` and `/mcp` is a client-side route: the editor page. A path under `/assets/` or
/// one that names a file (a dot in the last segment; diagram names have none) is a missing file, not a route.
fn spa_from(table: Table, method: &Method, path: &str) -> Response {
    let file =
        path.starts_with("/assets/") || path.rsplit('/').next().is_some_and(|s| s.contains('.'));
    if is_static(method, path) && !file {
        serve(table, "index.html")
    } else {
        StatusCode::NOT_FOUND.into_response()
    }
}

async fn spa(req: Request) -> Response {
    spa_from(assets::ASSETS, req.method(), req.uri().path())
}

async fn list(State(st): State<AppState>) -> Res {
    ok(json!(st.ws.lock().unwrap().list()))
}

#[derive(Deserialize)]
struct Create {
    name: String,
    diagram: Option<Diagram>,
}

async fn create(State(st): State<AppState>, b: Bytes) -> Res {
    let r: Create = body(&b)?;
    let rev = with_ws(&st, move |w| w.create(&r.name, r.diagram)).await??;
    ok(json!({ "rev": rev }))
}

async fn read(State(st): State<AppState>, Path(name): Path<String>) -> Res {
    let ws = st.ws.lock().unwrap();
    if let Ok((text, rev)) = ws.model(&name) {
        return ok(json!({ "kind": "model", "text": text, "rev": rev, "dt": ws.model_dt(&name) }));
    }
    let (diagram, rev) = ws.get(&name)?;
    ok(
        json!({ "kind": "diagram", "ports": actions::ports(&diagram), "diagram": diagram, "rev": rev }),
    )
}

#[derive(Deserialize)]
struct Put {
    diagram: Diagram,
    base_rev: Option<u64>,
}

async fn put(State(st): State<AppState>, Path(name): Path<String>, b: Bytes) -> Res {
    let r: Put = body(&b)?;
    let rev = with_ws(&st, move |w| w.replace(&name, r.base_rev, r.diagram)).await??;
    ok(json!({ "rev": rev }))
}

async fn remove(State(st): State<AppState>, Path(name): Path<String>) -> Res {
    with_ws(&st, move |w| w.delete(&name)).await??;
    ok(json!({}))
}

/// `{rev}`, plus `moved` when an arrange ran.
pub(super) fn edited(e: &Edited) -> Value {
    let mut v = json!({ "rev": e.rev });
    if let Some(m) = &e.moved {
        v["moved"] = json!(m);
    }
    v
}

/// An unknown layout is a request the layout cannot satisfy (422), not a malformed body.
pub(super) fn unknown_layout_in(ops: &[Value]) -> Option<String> {
    let arranges = ops.iter().filter(|o| o["op"] == "arrange");
    arranges
        .filter_map(|o| o["layout"].as_str())
        .find_map(layout::unknown_layout)
}

#[derive(Deserialize)]
struct Ops {
    ops: Vec<Op>,
    base_rev: Option<u64>,
}

async fn ops(State(st): State<AppState>, Path(name): Path<String>, b: Bytes) -> Res {
    let v: Value = body(&b)?;
    if let Some(m) = unknown_layout_in(v["ops"].as_array().map_or(&[], |a| a)) {
        return Err(refuse(StatusCode::UNPROCESSABLE_ENTITY, &m));
    }
    let r: Ops =
        serde_json::from_value(v).map_err(|e| refuse(StatusCode::BAD_REQUEST, &e.to_string()))?;
    let ws = st.ws.clone();
    let e = blocking(move || edit_shared(&ws, &name, r.base_rev, &r.ops)).await??;
    ok(edited(&e))
}

fn snapshot(st: &AppState, name: &str) -> Result<Diagram, ApiErr> {
    Ok(st.ws.lock().unwrap().get(name)?.0)
}

/// Run `f` on a blocking thread, outside the workspace lock.
pub(super) async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, ApiErr> {
    let busy =
        |e: tokio::task::JoinError| refuse(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string());
    tokio::task::spawn_blocking(f).await.map_err(busy)
}

/// Run `f` on the workspace on a blocking thread: edits write the disk under its lock.
async fn with_ws<T: Send + 'static>(
    st: &AppState,
    f: impl FnOnce(&mut Workspace) -> T + Send + 'static,
) -> Result<T, ApiErr> {
    let ws = st.ws.clone();
    blocking(move || f(&mut ws.lock().unwrap())).await
}

async fn validate(State(st): State<AppState>, Path(name): Path<String>) -> Res {
    let d = snapshot(&st, &name)?;
    let dir = st.cfg.dir.clone();
    ok(json!({ "issues": blocking(move || actions::validate(&d, &dir)).await? }))
}

async fn device_tags(State(st): State<AppState>, Path(name): Path<String>) -> Res {
    let d = snapshot(&st, &name)?;
    let dir = st.cfg.dir.clone();
    match blocking(move || actions::device_tags(&d, &dir)).await? {
        Ok(tags) => ok(json!({ "tags": tags })),
        Err(i) => Err(ApiErr(
            StatusCode::UNPROCESSABLE_ENTITY,
            json!({ "issues": [i] }),
        )),
    }
}

async fn device_configs(State(st): State<AppState>, Path(name): Path<String>) -> Res {
    let d = snapshot(&st, &name)?;
    let dir = st.cfg.dir.clone();
    let configs = blocking(move || actions::device_configs(&d, &dir))
        .await?
        .map_err(|e| refuse(StatusCode::BAD_REQUEST, &e))?;
    ok(json!({ "configs": configs }))
}

/// The stored ladder program `program` of diagram `name`, or the 404 for whichever is missing.
fn program_of(st: &AppState, name: &str, program: &str) -> Result<Program, ApiErr> {
    let mut d = snapshot(st, name)?;
    d.programs
        .remove(program)
        .ok_or_else(|| refuse(StatusCode::NOT_FOUND, &format!("no program `{program}`")))
}

/// The one-key map `{program: {..}}`: a field-device `<ladder><file>` that keeps the name for `<program>`.
async fn program_json(
    State(st): State<AppState>,
    Path((name, program)): Path<(String, String)>,
) -> Result<Response, ApiErr> {
    let p = program_of(&st, &name, &program)?;
    let json = json!(BTreeMap::from([(program, p)])).to_string();
    Ok((
        [(header::CONTENT_TYPE, "application/json")],
        yaml_safe(&json),
    )
        .into_response())
}

/// The loader reads JSON as YAML, which refuses these characters unless they are escaped. JSON has them only in strings.
fn yaml_safe(json: &str) -> String {
    let escape = |c| match c {
        '\u{7f}'..='\u{9f}' | '\u{fffe}' | '\u{ffff}' => format!("\\u{:04x}", c as u32),
        _ => c.to_string(),
    };
    json.chars().map(escape).collect()
}

async fn tc6_export(
    State(st): State<AppState>,
    Path((name, program)): Path<(String, String)>,
) -> Result<Response, ApiErr> {
    let p = program_of(&st, &name, &program)?;
    if p.st.is_some() {
        let e = WsError::Invalid("an ST program has no TC6 form".into());
        return Err(e.into());
    }
    Ok((
        [(header::CONTENT_TYPE, "application/xml")],
        tc6::export(&program, &p),
    )
        .into_response())
}

/// What is inside the feeder of a diagram or a run-only model. It comes from the feeder file, so it needs no run.
async fn feeder_inside(State(st): State<AppState>, Path(name): Path<String>) -> Res {
    let (src, _) = st.ws.lock().unwrap().source(&name)?;
    let got = blocking(move || actions::feeder_picture(&src, &st.cfg.dir)).await?;
    match got.map_err(|m| refuse(StatusCode::UNPROCESSABLE_ENTITY, &m))? {
        Some(p) => ok(json!(p)),
        None => Err(refuse(StatusCode::NOT_FOUND, "this model has no feeder")),
    }
}

async fn tags(State(st): State<AppState>, Path(name): Path<String>) -> Res {
    let (src, _) = st.ws.lock().unwrap().source(&name)?;
    let dir = st.cfg.dir.clone();
    match blocking(move || actions::tags(src, &dir)).await? {
        Ok(tags) => ok(json!({ "tags": tags })),
        Err(i) => Err(ApiErr(
            StatusCode::UNPROCESSABLE_ENTITY,
            json!({ "issues": [i] }),
        )),
    }
}

async fn simulate(State(st): State<AppState>, Path(name): Path<String>, b: Bytes) -> Res {
    let req: SimRequest = body(&b)?;
    let (src, _) = st.ws.lock().unwrap().source(&name)?;
    let dir = st.cfg.dir.clone();
    let (runs, n) = (st.runs.clone(), name.clone());
    let trace = blocking(move || {
        let trace = actions::simulate(src, &dir, &req)?;
        runs.simulated(&n, &req);
        Ok::<_, SimError>(trace)
    })
    .await??;
    ok(json!(trace))
}

async fn explain(
    State(st): State<AppState>,
    Path(name): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Res {
    let (d, _) = st.ws.lock().unwrap().source(&name)?;
    let tag = q.get("tag").map_or("", String::as_str);
    let (dir, tag) = (st.cfg.dir.clone(), tag.to_string());
    let text = blocking(move || actions::explain(d, &dir, &tag))
        .await?
        .map_err(|e| refuse(StatusCode::BAD_REQUEST, &e))?;
    ok(json!({ "text": text }))
}

impl From<SimError> for ApiErr {
    fn from(e: SimError) -> ApiErr {
        match e {
            SimError::Load(issues) => ApiErr(
                StatusCode::UNPROCESSABLE_ENTITY,
                json!({ "issues": issues }),
            ),
            SimError::Bad(m) => refuse(StatusCode::BAD_REQUEST, &m),
        }
    }
}

impl From<RunError> for ApiErr {
    fn from(e: RunError) -> ApiErr {
        match e {
            RunError::NotRunning | RunError::Gone => refuse(StatusCode::NOT_FOUND, &e.to_string()),
            RunError::AlreadyRunning | RunError::TooMany => {
                refuse(StatusCode::CONFLICT, &e.to_string())
            }
            RunError::Refused(_) => refuse(StatusCode::UNPROCESSABLE_ENTITY, &e.to_string()),
            RunError::Load(i) => ApiErr(
                StatusCode::UNPROCESSABLE_ENTITY,
                json!({ "error": i.message, "issues": [i] }),
            ),
        }
    }
}

#[derive(Deserialize)]
struct RunStart {
    publish_ms: Option<u64>,
    /// Open and drive the diagram's hardware (the page asks for this only after the arm walk-through).
    #[serde(default)]
    hardware: bool,
}

async fn run_start(State(st): State<AppState>, Path(name): Path<String>, b: Bytes) -> Res {
    let r: RunStart = body(&b)?;
    let (src, rev) = st.ws.lock().unwrap().source(&name)?;
    let (runs, dir) = (st.runs.clone(), st.cfg.dir.clone());
    let (publish, hardware) = (publish_interval(r.publish_ms), r.hardware);
    let ws = st.ws.clone();
    let tags = blocking(move || {
        let alive = || ws.lock().unwrap().source(&name).is_ok();
        runs.start(&name, src, rev, &dir, publish, hardware, alive)
    })
    .await??;
    ok(json!({ "tags": tags }))
}

/// Put the saved ladder programs into the live run (see `Runs::apply`).
async fn run_apply(State(st): State<AppState>, Path(name): Path<String>) -> Res {
    let (src, rev) = st.ws.lock().unwrap().source(&name)?;
    let (runs, dir) = (st.runs.clone(), st.cfg.dir.clone());
    blocking(move || runs.apply(&name, src, rev, &dir)).await??;
    ok(json!({ "rev": rev }))
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct AnalyzePower {
    n1: bool,
    /// Seconds N-1 may run: 30 when absent, clamped to 1..=120.
    budget_s: Option<f64>,
}

/// The N-1 slot when `n1` is true (409 when taken), else none.
pub(super) fn n1_slot(runs: &Runs, n1: bool) -> Result<Option<N1Slot>, ApiErr> {
    let busy = || {
        refuse(
            StatusCode::CONFLICT,
            "Another analysis is already running. Try again when it ends.",
        )
    };
    n1.then(|| runs.n1_slot().ok_or_else(busy)).transpose()
}

/// The reply for a snapshot: the balanced report (and its N-1 when asked) or the feeder report (422 when N-1 is asked).
fn power_reply(s: Snap, n1: bool, budget: Duration) -> Result<Value, ApiErr> {
    Ok(match s {
        Snap::Balanced(s) => {
            let mut v = json!(analyze::AnyReport::Balanced(analyze::report(&s)));
            if n1 {
                v["n1"] = json!(analyze::n_minus_1(&s, budget, analyze::free_threads()));
            }
            v
        }
        Snap::Feeder(_) if n1 => {
            return Err(refuse(StatusCode::UNPROCESSABLE_ENTITY, analyze::FEEDER_N1))
        }
        Snap::Feeder(f) => json!(analyze::AnyReport::Feeder(feeder::report(&f))),
    })
}

/// Report on the live power case of a run, and the N-1 table when asked. The snapshot is taken between two run ticks, and the
/// analysis then runs on a blocking thread with one core left free for the run (a panic there is a 500, see `blocking`).
async fn analyze_power(State(st): State<AppState>, Path(name): Path<String>, b: Bytes) -> Res {
    let r: AnalyzePower = body(&b)?;
    let budget = Duration::from_secs_f64(r.budget_s.unwrap_or(30.0).clamp(1.0, 120.0));
    let runs = st.runs.clone();
    // The slot moves into the blocking task, so it opens again when the task ends, even if the client leaves or the task panics.
    let slot = n1_slot(&runs, r.n1)?;
    let v = blocking(move || {
        let _slot = slot;
        let s = runs
            .power_snapshot(&name)?
            .map_err(|m| refuse(StatusCode::UNPROCESSABLE_ENTITY, m))?;
        let mut v = power_reply(s, r.n1, budget)?;
        let src = st.ws.lock().unwrap().source(&name);
        v["blocks"] = json!(src.map(|(s, _)| s.blocks()).unwrap_or_default());
        Ok::<_, ApiErr>(v)
    })
    .await??;
    ok(v)
}

/// The balanced snapshot of the live run, then `f` on it (a 422 text from `f` is a 422). Runs on a blocking thread, which
/// holds `slot` (if any) until it ends.
async fn dc_reply<T: Serialize + Send + 'static>(
    st: AppState,
    name: String,
    slot: Option<N1Slot>,
    feeder: &'static str,
    f: impl FnOnce(&Snapshot) -> Result<T, String> + Send + 'static,
) -> Res {
    let unp = |m: &str| refuse(StatusCode::UNPROCESSABLE_ENTITY, m);
    let v = blocking(move || {
        let _slot = slot;
        match (st.runs.power_snapshot(&name)?).map_err(unp)? {
            Snap::Feeder(_) => Err(unp(feeder)),
            Snap::Balanced(s) => f(&s).map(|v| json!(v)).map_err(|m| unp(&m)),
        }
    })
    .await??;
    ok(v)
}

/// The DC N-1 screen of the live power case. The body is ignored.
async fn analyze_screen(State(st): State<AppState>, Path(name): Path<String>) -> Res {
    dc_reply(st, name, None, ptdf::FEEDER_DC, ptdf::screen).await
}

/// The IEC 60909 short circuit currents of the live power case. The body is ignored.
async fn analyze_short_circuit(State(st): State<AppState>, Path(name): Path<String>) -> Res {
    dc_reply(st, name, None, sc::FEEDER_SC, |s| {
        sc::short_circuit(&s.case, &s.sc, &s.gen_dev, &s.branch_dev)
    })
    .await
}

/// The PV curve of the live power case (voltage stability margin). The body is ignored. It takes the N-1 slot.
async fn analyze_pv(State(st): State<AppState>, Path(name): Path<String>) -> Res {
    let slot = n1_slot(&st.runs, true)?;
    dc_reply(st, name, slot, cpf::FEEDER_STAB, |s| cpf::pv_curve(&s.case)).await
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct OpfReq {
    mode: OpfMode,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "lowercase")]
enum OpfMode {
    #[default]
    Dc,
    Ac,
}

/// The optimal power flow of the live power case: DC, or AC with `{"mode": "ac"}`. An empty body is DC. It takes the
/// N-1 slot.
async fn analyze_opf(State(st): State<AppState>, Path(name): Path<String>, b: Bytes) -> Res {
    let r: OpfReq = if b.is_empty() {
        OpfReq::default()
    } else {
        body(&b)?
    };
    let solve = match r.mode {
        OpfMode::Dc => opf::dc_opf,
        OpfMode::Ac => opf::ac_opf,
    };
    let slot = n1_slot(&st.runs, true)?;
    dc_reply(st, name, slot, opf::FEEDER_OPF, move |s| {
        let mut v = json!(solve(&s.case, &s.gen_dev, &s.branch_dev)?);
        v["now"] = json!(opf::present(s));
        Ok(v)
    })
    .await
}

#[derive(Deserialize)]
struct QvReq {
    bus: String,
}

/// The QV curve of one load bus of the live power case. It takes the N-1 slot.
async fn analyze_qv(State(st): State<AppState>, Path(name): Path<String>, b: Bytes) -> Res {
    let r: QvReq = body(&b)?;
    let slot = n1_slot(&st.runs, true)?;
    dc_reply(st, name, slot, cpf::FEEDER_STAB, move |s| {
        cpf::qv_curve(&s.case, &r.bus)
    })
    .await
}

#[derive(Deserialize)]
struct SensReq {
    branch: String,
}

/// The branch view of the live power case: the buses, generators and outages that move one branch flow most.
async fn analyze_sensitivity(
    State(st): State<AppState>,
    Path(name): Path<String>,
    b: Bytes,
) -> Res {
    let r: SensReq = body(&b)?;
    dc_reply(st, name, None, ptdf::FEEDER_DC, move |s| {
        ptdf::sensitivity(s, &r.branch)
    })
    .await
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct FixesReq {
    edits: Vec<Edit>,
    /// Seconds the search may run: 30 when absent, clamped to 1..=120.
    budget_s: Option<f64>,
}

/// The writes of a fix request: its edits, which may be none, and never a load factor.
fn fix_writes(es: Vec<Edit>, modes: &Modes) -> Result<Vec<(String, MValue)>, ApiErr> {
    if (es.iter()).any(|e| matches!(e, Edit::LoadScale { .. })) {
        let m = "Fix suggestions take outage and write edits only.";
        return Err(refuse(StatusCode::BAD_REQUEST, m));
    }
    Ok(if es.is_empty() {
        vec![]
    } else {
        edits(es, modes)?.writes
    })
}

/// A copy of the power model with `writes` mapped, or why there is none (a 422 text).
fn fix_copy(m: &Model, writes: &[(String, MValue)]) -> Result<(Power, Vec<(usize, f64)>), String> {
    m.power_copy(writes)?.ok_or_else(|| {
        match m.power_snapshot() {
            Err(e) => e,
            Ok(Snap::Feeder(_)) => fixes::FEEDER_FIXES,
            Ok(_) => analyze::CASE_EDITS_OFFLINE,
        }
        .to_string()
    })
}

/// Ranked fixes for the problems of the live power case with the request's edits written. The run thread gives a copy of
/// the power model, and the search runs off it on the N-1 slot. Nothing is written to the live run.
async fn analyze_fixes(State(st): State<AppState>, Path(name): Path<String>, b: Bytes) -> Res {
    let r: FixesReq = body(&b)?;
    let budget = Duration::from_secs_f64(r.budget_s.unwrap_or(30.0).clamp(1.0, 120.0));
    let modes = edit_modes(&st, &name, r.edits.iter()).await?;
    let writes = fix_writes(r.edits, &modes)?;
    let runs = st.runs.clone();
    let slot = n1_slot(&runs, true)?;
    let v = blocking(move || {
        let _slot = slot;
        let (p, base) = (runs.read_model(&name, move |m| fix_copy(m, &writes))?)
            .map_err(|m| refuse(StatusCode::UNPROCESSABLE_ENTITY, &m))?;
        let f = fixes::suggest(&p, &base, budget, analyze::free_threads());
        Ok::<_, ApiErr>(json!(f))
    })
    .await??;
    ok(v)
}

/// Length of an offline preview, in seconds of model time, when the request has no `seconds`.
const PREVIEW_S: f64 = 60.0;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Edit {
    Outage { element: String },
    LoadScale { factor: f64 },
    Write { tag: String, value: Value },
}

#[derive(Deserialize)]
struct ScenarioReq {
    edits: Vec<Edit>,
    #[serde(default)]
    tags: Vec<String>,
    seconds: Option<f64>,
}

/// The edits of a request as writes, the product of the load factors, and whether an edit needs the power path.
struct Edits {
    writes: Vec<(String, MValue)>,
    factor: Option<f64>,
    power_only: bool,
}

/// Tag -> mode names (`None`: no modes), for every tag of a diagram.
type Modes = HashMap<String, Option<Vec<String>>>;

/// The `Modes` the edits need. The diagram is loaded only when a written value is not a number or a bool (a mode name, or a
/// mistake); one that does not load has no tags.
async fn edit_modes<'a>(
    st: &AppState,
    name: &str,
    mut es: impl Iterator<Item = &'a Edit>,
) -> Result<Modes, ApiErr> {
    let named = es.any(
        |e| matches!(e, Edit::Write { value, .. } if !(value.is_number() || value.is_boolean())),
    );
    if !named {
        return Ok(Modes::new());
    }
    let (src, _) = st.ws.lock().unwrap().source(name)?;
    let dir = st.cfg.dir.clone();
    let tags = blocking(move || actions::tags(src, &dir)).await?;
    Ok(tags
        .into_iter()
        .flatten()
        .map(|t| (t.tag, t.modes))
        .collect())
}

/// The check of a saved list. A name written to a tag the diagram no longer has (or to a diagram that does not load) is
/// kept, so one stale scenario does not lock the list; the run refuses it.
fn check_saved(mut es: Vec<Edit>, modes: &Modes) -> Result<(), ApiErr> {
    for e in &mut es {
        if let Edit::Write { tag, value } = e {
            if value.is_string() && !modes.contains_key(tag) {
                *value = json!(0);
            }
        }
    }
    edits(es, modes).map(drop)
}

fn edits(es: Vec<Edit>, modes: &Modes) -> Result<Edits, ApiErr> {
    let bad = |m: &str| refuse(StatusCode::BAD_REQUEST, m);
    if es.is_empty() {
        return Err(bad("A scenario needs at least one edit."));
    }
    let mut out = Edits {
        writes: vec![],
        factor: None,
        power_only: false,
    };
    for e in es {
        match e {
            Edit::Outage { element } => {
                out.power_only = true;
                let v = MValue::Binary(false);
                out.writes.push((format!("{element}.active"), v));
            }
            Edit::LoadScale { factor } => {
                let product = out.factor.unwrap_or(1.0) * factor;
                if !(product.is_finite() && product > 0.0) {
                    return Err(bad(
                        "The load factors must be numbers above 0, and their product must stay above 0 and finite.",
                    ));
                }
                out.power_only = true;
                out.factor = Some(product);
            }
            Edit::Write { tag, value } => {
                let v =
                    actions::write_value(&tag, &value, modes.get(&tag).and_then(|m| m.as_deref()))
                        .map_err(|m| bad(&m))?;
                out.writes.push((tag, v));
            }
        }
    }
    Ok(out)
}

/// Base, scenario and change of two power snapshots, the scenario with its loads scaled by `factor`.
fn power_compare(base: &Snapshot, mut scen: Snapshot, factor: Option<f64>) -> Value {
    if let Some(f) = factor {
        analyze::scale_loads(&mut scen, f);
    }
    let (b, s) = (analyze::report(base), analyze::report(&scen));
    let d = analyze::delta(&b, &s);
    json!({
        "path": "power",
        "base": analyze::AnyReport::Balanced(b),
        "scenario": analyze::AnyReport::Balanced(s),
        "delta": d,
    })
}

/// The reply for the snapshots of a scenario, or, when the run has none, the offline preview.
fn scenario_reply(
    pair: Option<(Snapshot, Snapshot)>,
    e: &Edits,
    (src, dir): (Source, &FsPath),
    (tags, seconds): (&[String], f64),
) -> Result<Value, ApiErr> {
    match pair {
        Some((b, s)) => Ok(power_compare(&b, s, e.factor)),
        None if e.power_only => Err(refuse(
            StatusCode::UNPROCESSABLE_ENTITY,
            analyze::CASE_EDITS_OFFLINE,
        )),
        None => {
            let p = actions::preview(src, dir, &e.writes, tags, seconds)?;
            Ok(
                json!({ "path": "cyber", "seconds": seconds, "base": p.base, "scenario": p.scenario }),
            )
        }
    }
}

/// One what-if on the live run. The run thread copies the power case. The server solves the copy as it is and with the
/// edits, off the run thread. Or, when a write names a tag outside a balanced power model, the saved diagram runs
/// offline twice. Nothing is written to the live run.
async fn analyze_scenarios(State(st): State<AppState>, Path(name): Path<String>, b: Bytes) -> Res {
    let r: ScenarioReq = body(&b)?;
    let modes = edit_modes(&st, &name, r.edits.iter()).await?;
    let e = edits(r.edits, &modes)?;
    let (src, _) = st.ws.lock().unwrap().source(&name)?;
    let (runs, dir) = (st.runs.clone(), st.cfg.dir.clone());
    let seconds = r.seconds.unwrap_or(PREVIEW_S);
    let v = blocking(move || {
        let w = e.writes.clone();
        let pair = runs
            .read_model(&name, move |m| m.power_scenario(&w))?
            .map_err(|m| refuse(StatusCode::UNPROCESSABLE_ENTITY, &m))?;
        scenario_reply(pair, &e, (src, &dir), (&r.tags, seconds))
    })
    .await?;
    ok(v?)
}

/// The scenario list of a diagram, as `<dir>/scenarios/<name>.yaml` holds it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Saved {
    scenarios: Vec<SavedScenario>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct SavedScenario {
    edits: Vec<Edit>,
}

fn scenarios_path(dir: &FsPath, name: &str) -> PathBuf {
    dir.join("scenarios").join(format!("{name}.yaml"))
}

async fn get_scenarios(State(st): State<AppState>, Path(name): Path<String>) -> Res {
    st.ws.lock().unwrap().source(&name)?;
    let text = match std::fs::read_to_string(scenarios_path(&st.cfg.dir, &name)) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return ok(json!({ "scenarios": [] }))
        }
        Err(e) => return Err(refuse(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string())),
    };
    let s: Saved = serde_saphyr::from_str(&text).map_err(|e| {
        let m = format!("scenarios/{name}.yaml does not parse: {e}");
        refuse(StatusCode::UNPROCESSABLE_ENTITY, &m)
    })?;
    let modes = edit_modes(&st, &name, s.scenarios.iter().flat_map(|c| &c.edits)).await?;
    for sc in &s.scenarios {
        check_saved(sc.edits.clone(), &modes).map_err(|ApiErr(_, v)| {
            let m = format!(
                "scenarios/{name}.yaml: {}",
                v["error"].as_str().unwrap_or("")
            );
            refuse(StatusCode::UNPROCESSABLE_ENTITY, &m)
        })?;
    }
    ok(json!(s))
}

/// Write the list to `path`, or remove the file when the list is empty.
fn store_scenarios(path: &FsPath, s: &Saved) -> std::io::Result<()> {
    if s.scenarios.is_empty() {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    std::fs::create_dir_all(path.parent().unwrap())?;
    let text = serde_saphyr::to_string(s).expect("a scenario list always serializes");
    super::workspace::write_atomic(path, &text)
}

async fn put_scenarios(State(st): State<AppState>, Path(name): Path<String>, b: Bytes) -> Res {
    let s: Saved = body(&b)?;
    st.ws.lock().unwrap().source(&name)?;
    let modes = edit_modes(&st, &name, s.scenarios.iter().flat_map(|c| &c.edits)).await?;
    for sc in &s.scenarios {
        check_saved(sc.edits.clone(), &modes)?;
    }
    let path = scenarios_path(&st.cfg.dir, &name);
    let (p, l) = (path, s.clone());
    blocking(move || store_scenarios(&p, &l))
        .await?
        .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))?;
    ok(json!(s))
}

#[derive(Deserialize)]
struct RunWrite {
    tag: String,
    value: Value,
}

#[derive(Deserialize)]
struct RunWrites {
    writes: Vec<RunWrite>,
}

async fn run_writes(State(st): State<AppState>, Path(name): Path<String>, b: Bytes) -> Res {
    let r: RunWrites = body(&b)?;
    let writes: Vec<_> = r.writes.into_iter().map(|w| (w.tag, w.value)).collect();
    ok(json!({ "refused": st.runs.write(&name, &writes)? }))
}

async fn run_stop(State(st): State<AppState>, Path(name): Path<String>) -> Res {
    let runs = st.runs.clone();
    blocking(move || runs.stop(&name, "stopped")).await??;
    ok(json!({}))
}

/// Speed, pause or one step (see `Runs::set_clock`).
async fn run_clock(State(st): State<AppState>, Path(name): Path<String>, b: Bytes) -> Res {
    let c: run::SetClock = body(&b)?;
    let runs = st.runs.clone();
    ok(json!(blocking(move || runs.set_clock(&name, c)).await??))
}

/// A moment of the run, in simulated seconds.
#[derive(Deserialize)]
struct Moment {
    t: f64,
}

/// Look at a moment of the run, or go on from it (`Runs::look`, `Runs::back`).
async fn run_moment(
    State(st): State<AppState>,
    Path(name): Path<String>,
    b: Bytes,
    turn: fn(&Runs, &str, f64) -> Result<RunEvent, RunError>,
) -> Res {
    let (runs, at) = (st.runs.clone(), body::<Moment>(&b)?);
    ok(json!(blocking(move || turn(&runs, &name, at.t)).await??))
}

async fn run_disarm(State(st): State<AppState>, Path(name): Path<String>) -> Res {
    let runs = st.runs.clone();
    blocking(move || runs.disarm(&name)).await??;
    ok(json!({}))
}

/// Connect to the diagram's hardware and poll it once; nothing is written.
async fn hardware_check(State(st): State<AppState>, Path(name): Path<String>) -> Res {
    let d = snapshot(&st, &name)?;
    let dir = st.cfg.dir.clone();
    let devices = blocking(move || run::hardware_check(&d, &dir)).await??;
    ok(json!({ "devices": devices }))
}

async fn run_status(State(st): State<AppState>, Path(name): Path<String>) -> Res {
    let e: RunEvent = st.runs.status(&name).ok_or(RunError::NotRunning)?;
    ok(json!(e))
}

async fn run_history(State(st): State<AppState>, Path(name): Path<String>) -> Res {
    ok(json!(st.runs.history(&name)?))
}

async fn run_list(State(st): State<AppState>) -> Res {
    ok(json!(st.runs.list()))
}

#[derive(Deserialize)]
struct BundleReq {
    arch: String,
}

fn arch(s: &str) -> Result<Arch, ApiErr> {
    Arch::parse(s).map_err(|e| refuse(StatusCode::BAD_REQUEST, e))
}

async fn bundle(State(st): State<AppState>, Path(name): Path<String>, b: Bytes) -> Res {
    let arch = arch(&body::<BundleReq>(&b)?.arch)?;
    let (d, _) = st.ws.lock().unwrap().source(&name)?; // 400 for a bad name, 404 for a file we do not hold
    let (dir, bases) = (st.cfg.dir.clone(), st.cfg.bases.clone());
    let out = blocking(move || actions::bundle(&name, d, &dir, arch, &bases))
        .await?
        .map_err(|e| refuse(StatusCode::BAD_REQUEST, &e))?;
    let file = out.file_name().unwrap_or_default().to_string_lossy();
    ok(json!({ "path": format!("bundles/{file}"), "url": format!("/api/bundles/{file}") }))
}

#[derive(Deserialize)]
struct ImportReq {
    name: String,
    format: CaseFormat,
    text: String,
}

async fn import(State(st): State<AppState>, b: Bytes) -> Res {
    let r: ImportReq = body(&b)?;
    if !name_ok(&r.name) {
        return Err(WsError::BadName(r.name).into());
    }
    let (d, warnings) = blocking(move || actions::import(&r.text, r.format))
        .await?
        .map_err(|e| refuse(StatusCode::BAD_REQUEST, &e))?;
    let rev = with_ws(&st, move |w| w.create(&r.name, Some(d))).await??;
    ok(json!({ "rev": rev, "warnings": warnings }))
}

#[derive(Deserialize)]
struct NewFromTemplate {
    name: String,
}

/// What a template is, for a picker: its manifest and whether its data has to be fetched first.
pub(super) fn template_info(t: &Template) -> Value {
    let mut v = json!(t.manifest);
    v["needs_data"] = json!(t
        .manifest
        .data
        .as_ref()
        .is_some_and(|d| d.mode == DataMode::Fetch));
    v
}

pub(super) fn created(c: &Created) -> Value {
    json!({ "rev": c.rev, "kind": c.kind, "notice": c.notice })
}

pub(super) fn new_from_template(
    ws: &Shared,
    template: &str,
    name: &str,
) -> Result<Created, WsError> {
    let t = templates::find(template).ok_or_else(|| WsError::NoTemplate(template.into()))?;
    ws.lock().unwrap().create_from_template(&t, name)
}

async fn template_list() -> Res {
    ok(json!(templates::all()
        .iter()
        .map(template_info)
        .collect::<Vec<_>>()))
}

async fn template_new(State(st): State<AppState>, Path(template): Path<String>, b: Bytes) -> Res {
    let r: NewFromTemplate = body(&b)?;
    ok(created(&new_from_template(&st.ws, &template, &r.name)?))
}

async fn suggest(State(st): State<AppState>, Query(a): Query<super::suggest::Args>) -> Res {
    ok(super::suggest::answer(&st.ws, &st.cfg.dir, &a)?)
}

// ---- lessons: the learner's work is the workspace diagram `lesson-<name>`; the rest is computed from the lesson ------

async fn lessons_list() -> Res {
    ok(json!(actions::lessons_list()))
}

async fn lesson_get(Path(name): Path<String>) -> Res {
    ok(json!(actions::lesson_get(&name)?))
}

async fn lesson_start(State(st): State<AppState>, Path(name): Path<String>) -> Res {
    let s = actions::lesson_start(&st.ws, &name)?;
    st.runs.forget_writes(&s.diagram);
    ok(json!(s))
}

async fn lesson_hint(Path((name, n, level)): Path<(String, usize, usize)>) -> Res {
    ok(json!({ "hint": actions::lesson_hint(&name, n, level)? }))
}

async fn lesson_check(State(st): State<AppState>, Path((name, n)): Path<(String, usize)>) -> Res {
    let diagram = actions::lesson_diagram(&name);
    let src = st.ws.lock().unwrap().source(&diagram)?.0;
    let (dir, wrote) = (st.cfg.dir.clone(), st.runs.wrote(&diagram));
    let results = blocking(move || actions::lesson_check(src, &dir, &name, n, &wrote)).await??;
    ok(json!({ "results": results }))
}

async fn lesson_show(Path((name, n)): Path<(String, usize)>) -> Res {
    ok(json!({ "ops": actions::lesson_show(&name, n)? }))
}

async fn lesson_reset(Path((name, n)): Path<(String, usize)>) -> Res {
    ok(json!({ "diagram": actions::lesson_reset(&name, n)? }))
}

async fn lesson_score(State(st): State<AppState>, Path(name): Path<String>) -> Res {
    actions::lesson_can_score(&name)?;
    let d = snapshot(&st, &actions::lesson_diagram(&name))?;
    let dir = st.cfg.dir.clone();
    ok(json!(
        blocking(move || actions::lesson_score(&d, &dir, &name)).await??
    ))
}

/// `<name>-<arch>`, the only file names `bundle` writes.
fn bundle_file(file: &str) -> bool {
    file.rsplit_once('-')
        .is_some_and(|(n, a)| name_ok(n) && matches!(a, "x86_64" | "aarch64"))
}

async fn download(
    State(st): State<AppState>,
    Path(file): Path<String>,
) -> Result<Response, ApiErr> {
    if !bundle_file(&file) {
        return Err(refuse(StatusCode::BAD_REQUEST, "not a bundle file name"));
    }
    let bytes = tokio::fs::read(st.cfg.dir.join("bundles").join(&file))
        .await
        .map_err(|_| refuse(StatusCode::NOT_FOUND, "no such bundle"))?;
    Ok(([(header::CONTENT_TYPE, "application/octet-stream")], bytes).into_response())
}

fn run_event(r: Result<RunEvent, BroadcastStreamRecvError>) -> Result<sse::Event, Infallible> {
    let e = sse::Event::default();
    Ok(match r {
        Ok(ev) => e.event("run").json_data(&ev).unwrap_or_default(),
        Err(_) => e.event("resync").data(""),
    })
}

fn sse_event(r: Result<Event, BroadcastStreamRecvError>) -> Result<sse::Event, Infallible> {
    let e = sse::Event::default();
    Ok(match r {
        Ok(ev) => {
            let kind = match ev.kind {
                EventKind::Changed => "change",
                EventKind::Deleted => "deleted",
                EventKind::Error => "error",
            };
            e.event(kind).json_data(&ev).unwrap_or_default()
        }
        // the receiver fell behind: tell the client to reload everything
        Err(_) => e.event("resync").data(""),
    })
}

/// Disarms the armed runs when dropped.
struct Disarmer(Arc<Runs>);

impl Drop for Disarmer {
    fn drop(&mut self) {
        self.0.disarm_all();
    }
}

fn range_event(
    r: Result<super::range_live::Stamped, BroadcastStreamRecvError>,
) -> Result<sse::Event, Infallible> {
    Ok(sse::Event::default()
        .event("range")
        .json_data(super::range_live::frame(r))
        .unwrap_or_default())
}

async fn events(
    State(st): State<AppState>,
) -> Sse<impl Stream<Item = Result<sse::Event, Infallible>>> {
    let rx = st.ws.lock().unwrap().subscribe();
    let runs = BroadcastStream::new(st.runs.subscribe()).map(run_event);
    let range = BroadcastStream::new(st.range.hub.subscribe()).map(range_event);
    let guard = (Disarmer(st.runs.clone()), st.range.hub.client());
    let stream = BroadcastStream::new(rx)
        .map(sse_event)
        .merge(runs)
        .merge(range);
    // the page's live connection closing (a reload, a closed tab) disarms every armed run and, as the last one, stops the
    // range polling
    let stream = stream.map(move |e| {
        let _held = &guard;
        e
    });
    Sse::new(stream).keep_alive(KeepAlive::default())
}

// ---- tutor: the key is held in memory, never returned; the provider is called from the server --------------------

#[cfg(feature = "elastic")]
async fn tutor_key_get(State(st): State<AppState>) -> Res {
    ok(json!({ "configured": st.tutor.keys.configured() }))
}

#[cfg(feature = "elastic")]
async fn tutor_key_clear(State(st): State<AppState>) -> Res {
    st.tutor.keys.clear();
    ok(json!({ "configured": false }))
}

/// Only over loopback, from a loopback peer. The errors never repeat the body (a serde message can quote a value).
#[cfg(feature = "elastic")]
async fn tutor_key_set(State(st): State<AppState>, req: Request) -> Res {
    let peer = req
        .extensions()
        .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
        .map(|c| c.0);
    if !st.tutor.key_allowed(peer) {
        return Err(refuse(
            StatusCode::FORBIDDEN,
            "the API key is accepted only from this machine, on a loopback --listen address",
        ));
    }
    let b = axum::body::to_bytes(req.into_body(), 4096)
        .await
        .map_err(|_| refuse(StatusCode::BAD_REQUEST, "the body is too large"))?;
    let key = serde_json::from_slice::<Value>(&b)
        .ok()
        .and_then(|v| v["key"].as_str().map(String::from))
        .ok_or_else(|| refuse(StatusCode::BAD_REQUEST, "send {\"key\": \"...\"}"))?;
    st.tutor
        .keys
        .set(&key)
        .map_err(|m| refuse(StatusCode::BAD_REQUEST, &m))?;
    ok(json!({ "configured": true }))
}

#[cfg(feature = "elastic")]
async fn tutor_ask(State(st): State<AppState>, b: Bytes) -> Res {
    let r: super::tutor::AskRequest = body(&b)?;
    let key = st
        .tutor
        .keys
        .get()
        .ok_or_else(|| refuse(StatusCode::CONFLICT, "no API key is set"))?;
    match blocking(move || super::tutor::ask(&st, &key, &r)).await? {
        Ok(answer) => ok(json!({ "answer": answer })),
        Err(m) => Err(refuse(StatusCode::BAD_GATEWAY, &m)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: Table = &[("index.html", b"<div id=root>"), ("assets/a.js", b"x=1")];

    fn head(r: &Response, name: header::HeaderName) -> String {
        r.headers()[name].to_str().unwrap().to_string()
    }

    #[test]
    fn files_carry_type_csp_and_cache() {
        let r = serve(T, "assets/a.js");
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(
            head(&r, header::CONTENT_TYPE),
            "text/javascript; charset=utf-8"
        );
        assert_eq!(head(&r, header::CONTENT_SECURITY_POLICY), CSP);
        for part in [
            "frame-ancestors 'none'",
            "base-uri 'none'",
            "form-action 'self'",
        ] {
            assert!(CSP.contains(part), "{part}");
        }
        assert_eq!(head(&r, header::X_CONTENT_TYPE_OPTIONS), "nosniff");
        assert_eq!(head(&r, header::REFERRER_POLICY), "no-referrer");
        assert_eq!(
            head(&r, header::CACHE_CONTROL),
            "max-age=31536000, immutable"
        );
        let r = serve(T, "index.html");
        assert_eq!(head(&r, header::CACHE_CONTROL), "no-cache");
        assert_eq!(serve(T, "assets/b.js").status(), StatusCode::NOT_FOUND);
        assert_eq!(serve(&[], "index.html").status(), StatusCode::NOT_FOUND);
    }

    #[test]
    fn root_is_the_index_or_the_notice() {
        let r = root_from(T);
        assert_eq!(head(&r, header::CACHE_CONTROL), "no-cache");
        let r = root_from(&[]);
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(head(&r, header::CONTENT_SECURITY_POLICY), CSP);
        assert_eq!(head(&r, header::CONTENT_TYPE), "text/html; charset=utf-8");
    }

    #[test]
    fn spa_serves_index_for_client_routes_only() {
        let g = Method::GET;
        assert_eq!(spa_from(T, &g, "/ieee9").status(), StatusCode::OK);
        assert_eq!(spa_from(&[], &g, "/ieee9").status(), StatusCode::NOT_FOUND);
        assert_eq!(spa_from(T, &g, "/api/x").status(), StatusCode::NOT_FOUND);
        assert_eq!(spa_from(T, &g, "/mcp/x").status(), StatusCode::NOT_FOUND);
        for p in [
            "/assets/x/y.js",
            "/assets/",
            "/assets/nope",
            "/x/favicon.ico",
            "/a.b",
        ] {
            assert_eq!(spa_from(T, &g, p).status(), StatusCode::NOT_FOUND, "{p}");
        }
        assert_eq!(spa_from(T, &g, "/a.b/c").status(), StatusCode::OK);
        assert_eq!(
            spa_from(T, &Method::POST, "/x").status(),
            StatusCode::NOT_FOUND
        );
    }

    #[test]
    fn token_compare_and_decode() {
        assert!(same("abc", "abc") && !same("abc", "abx") && !same("abc", "ab") && !same("", "a"));
        assert!(same("", ""));
        assert_eq!(percent_decode("a%20b%2Fc%25"), "a b/c%");
        assert_eq!(percent_decode("%zz%4"), "%zz%4");
        assert_eq!(percent_decode("a+b"), "a+b");
        assert_eq!(percent_decode("%41%"), "A%");
    }

    #[test]
    fn static_means_a_get_outside_api_and_mcp() {
        let g = Method::GET;
        for p in ["/", "/assets/a.js", "/apix", "/mcpx", "/ap", "/x/api"] {
            assert!(is_static(&g, p), "{p}");
        }
        for p in ["/api", "/api/", "/api/events", "/mcp", "/mcp/x"] {
            assert!(!is_static(&g, p), "{p}");
        }
        assert!(!is_static(&Method::POST, "/"));
    }
}
