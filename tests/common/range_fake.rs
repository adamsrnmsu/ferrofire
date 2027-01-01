//! Fake requesters for the range tests: no sockets, no clock. Shared by studio_range_live and studio_range_safety.
#![allow(dead_code)]
use ferrofire::studio::range::{Endpoints, NodeConfig, RNode, Range};
use ferrofire::studio::range_live::{Connector, RangeHub};
use ferrofire::transport::Requester;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};

pub type Reply = Arc<dyn Fn(&str) -> Result<String, String> + Send + Sync>;

/// Answers each endpoint from a closure and counts what was opened and how many calls ran at once.
#[derive(Default)]
pub struct Fake {
    pub routes: Mutex<BTreeMap<String, Reply>>,
    pub opened: Mutex<Vec<String>>,
    pub busy: AtomicUsize,
    pub peak: AtomicUsize,
    /// Endpoints a TCP connect to is refused, and the endpoints it was tried on.
    pub closed: Mutex<Vec<String>>,
    pub reached: Mutex<Vec<String>>,
}

pub struct Req(pub Reply, pub Arc<Fake>);

impl Requester for Req {
    fn call(&mut self, req: &[u8]) -> Result<Vec<u8>, String> {
        let now = self.1.busy.fetch_add(1, SeqCst) + 1;
        self.1.peak.fetch_max(now, SeqCst);
        let r = (self.0)(&String::from_utf8_lossy(req));
        self.1.busy.fetch_sub(1, SeqCst);
        r.map(|s| format!("{s}\0").into_bytes())
    }
}

pub struct FakeNet(pub Arc<Fake>);

impl Connector for FakeNet {
    fn open(&self, endpoint: &str) -> Result<Box<dyn Requester>, String> {
        self.0.opened.lock().unwrap().push(endpoint.into());
        let r = self.0.routes.lock().unwrap().get(endpoint).cloned();
        Ok(Box::new(Req(r.ok_or("no route")?, self.0.clone())))
    }

    fn reach(&self, endpoint: &str) -> Result<(), String> {
        self.0.reached.lock().unwrap().push(endpoint.into());
        match self.0.closed.lock().unwrap().iter().any(|c| c == endpoint) {
            true => Err("connection refused".into()),
            false => Ok(()),
        }
    }
}

impl Fake {
    pub fn on(&self, ep: &str, f: impl Fn(&str) -> Result<String, String> + Send + Sync + 'static) {
        self.routes.lock().unwrap().insert(ep.into(), Arc::new(f));
    }
    pub fn opens(&self) -> usize {
        self.opened.lock().unwrap().len()
    }
    pub fn sockets(&self) -> usize {
        self.opens() + self.reached.lock().unwrap().len()
    }
}

pub fn hub() -> (Arc<RangeHub>, Arc<Fake>) {
    let f = Arc::new(Fake::default());
    (Arc::new(RangeHub::new(Arc::new(FakeNet(f.clone())))), f)
}

pub const REP: &str = "tcp://10.0.0.1:5555";

pub fn node(host: &str, role: &str, e: Endpoints, tags: &[&str]) -> RNode {
    RNode {
        host: host.into(),
        role: role.into(),
        os: "linux".into(),
        ifaces: vec![],
        provider: None,
        endpoints: e,
        config: (!tags.is_empty()).then(|| NodeConfig {
            servers: vec![],
            tags: tags.iter().map(|t| t.to_string()).collect(),
            ..Default::default()
        }),
        decoy: false,
        points: vec![],
    }
}

pub fn ctl(host: &str, tags: &[&str]) -> RNode {
    node(
        host,
        "fd-server",
        Endpoints {
            rep: Some(REP.into()),
            control: Some(format!("tcp://{host}:1340")),
            ..Default::default()
        },
        tags,
    )
}

pub fn range(fds: Vec<RNode>) -> Range {
    let p = node(
        "prov",
        "provider",
        Endpoints {
            rep: Some(REP.into()),
            ..Default::default()
        },
        &[],
    );
    Range {
        name: "t".into(),
        nodes: [vec![p], fds].concat(),
        ..Default::default()
    }
}

pub const OK: &str = r#"ACK={"provider_ok":true,"cycle":3}"#;

pub const SOAP: &str = "tests/fixtures/range/soap";

/// The soap range behind the router, its hub on `f`, and its own `--dir` (the audit file lands there).
pub fn app(
    f: &Arc<Fake>,
    name: &str,
) -> (
    axum::Router,
    ferrofire::studio::http::AppState,
    std::path::PathBuf,
) {
    app_at(f, name, std::path::Path::new(SOAP))
}

/// `app` with the range of another directory.
pub fn app_at(
    f: &Arc<Fake>,
    name: &str,
    range: &std::path::Path,
) -> (
    axum::Router,
    ferrofire::studio::http::AppState,
    std::path::PathBuf,
) {
    use clap::Parser;
    #[derive(Parser)]
    struct W {
        #[command(flatten)]
        a: ferrofire::studio::StudioArgs,
    }
    let d = std::env::temp_dir().join(format!("ff-live-{}-{name}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let a = W::parse_from(["x", "--dir", d.to_str().unwrap(), "--range", SOAP]).a;
    let mut st = ferrofire::studio::state(&a).unwrap();
    let hub = Arc::new(RangeHub::new(Arc::new(FakeNet(f.clone()))));
    st.range = Arc::new(
        ferrofire::studio::range_http::RangeState::open(range)
            .unwrap()
            .with_hub(hub)
            .with_audit(d.join("range-audit.jsonl")),
    );
    (ferrofire::studio::http::router(st.clone()), st, d)
}

pub async fn go(app: &axum::Router, method: &str, uri: &str) -> (u16, serde_json::Value) {
    gob(app, method, uri, "").await
}

/// A request with a JSON body.
pub async fn gob(
    app: &axum::Router,
    method: &str,
    uri: &str,
    body: &str,
) -> (u16, serde_json::Value) {
    use tower::ServiceExt;
    let r = axum::http::Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "localhost")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(body.to_string()))
        .unwrap();
    let resp = app.clone().oneshot(r).await.unwrap();
    let s = resp.status().as_u16();
    let b = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (s, serde_json::from_slice(&b).unwrap_or_default())
}
