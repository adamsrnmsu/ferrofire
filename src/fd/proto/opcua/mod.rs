//! `<opcua-server>` (docs/opc-gateway-spec.md sections 5, 6 and 9): every `<node>` is a `Double` variable `ns=2;s=<tag>` under
//! Objects, SecurityPolicy None, anonymous. A sampler copies the tags into the address space every 100 ms, with a status from
//! the node's `<status-tag>`. A client write to a node with a `<write-tag>` goes to the store with a ledger entry (`via: opcua`).
//! The server URI must differ from the namespace URI, or the crate gives the namespace index 1 (the server) instead of 2.

use super::super::config::{number, require, text, ConfigError, Opts, Tags};
use super::super::control::label;
use super::super::store::Store;
use super::Module;
use crate::model::{Kind, Value};
use async_trait::async_trait;
use opcua::nodes::VariableBuilder;
use opcua::server::address_space::AddressSpace;
use opcua::server::diagnostics::NamespaceMetadata;
use opcua::server::node_manager::memory::{
    InMemoryNodeManager, InMemoryNodeManagerBuilder, InMemoryNodeManagerImpl,
};
use opcua::server::node_manager::{RequestContext, ServerContext, WriteNode};
use opcua::server::ServerBuilder;
use opcua::sync::RwLock;
use opcua::types::{DataTypeId, DataValue, DateTime, NodeId, ObjectId, StatusCode, Variant};
use roxmltree::Node;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

const DEFAULT_ENDPOINT: &str = "tcp://0.0.0.0:4840";
const DEFAULT_NAMESPACE: &str = "urn:waterway:opc";
const APP_URI: &str = "urn:ferrofire:opc";
/// How often the sampler copies the tags into the address space: the fastest a subscriber sees a change (spec section 6).
const SAMPLE: Duration = Duration::from_millis(100);
/// The `by` of a write from a client that gave no application name.
const NOBODY: &str = "opcua";

pub struct Server {
    addr: SocketAddr,
    namespace: String,
    nodes: Vec<Point>,
}

/// One node: the value of `tag`.
#[derive(Clone, Debug, PartialEq)]
struct Point {
    /// The node id string `ns=2;s=<name>`: `<name>`, or the tag when the node has none.
    name: String,
    tag: String,
    write: Option<Write>,
    /// A binary tag, true while the source of `tag` answers (a fep client's `<status-tag>`).
    status: Option<String>,
}

/// Where a client write of a node goes.
#[derive(Clone, Debug, PartialEq)]
struct Write {
    tag: String,
    kind: Kind,
    /// `(min, max)` of the 16-bit register behind the tag: a write is rounded to the nearest count of it.
    range: Option<(f64, f64)>,
}

/// Whether `tag` exists; an unknown one is a warning (an error under `--strict`) and the caller skips it.
fn known(tags: &Tags, tag: &str, opts: &Opts) -> Result<Option<Kind>, ConfigError> {
    let kind = tags.kind(tag);
    if kind.is_none() {
        opts.warn(format!(
            "<opcua-server>: unknown tag `{}` skipped",
            crate::hint::show(tag)
        ))?;
    }
    Ok(kind)
}

fn write_point(n: Node, tags: &Tags, opts: &Opts) -> Result<Option<Write>, ConfigError> {
    let Some(tag) = text(n, "write-tag") else {
        return Ok(None);
    };
    let range = number::<f64>(n, "min-value")?.zip(number::<f64>(n, "max-value")?);
    Ok(known(tags, &tag, opts)?.map(|kind| Write { tag, kind, range }))
}

fn point(n: Node, tags: &Tags, opts: &Opts) -> Result<Option<Point>, ConfigError> {
    let tag = require(n, "tag")?;
    if known(tags, &tag, opts)?.is_none() {
        return Ok(None);
    }
    let status = match text(n, "status-tag") {
        Some(t) if tags.mapped(&t, Kind::Binary, opts)? => Some(t),
        _ => None,
    };
    let write = write_point(n, tags, opts)?;
    let name = text(n, "name").unwrap_or_else(|| tag.clone());
    Ok(Some(Point {
        name,
        tag,
        write,
        status,
    }))
}

/// What a node shows: the tag value (3 decimals as in Python, a binary tag as 1 or 0) and a status. `up` is the status tag
/// (`None`: the node has none). `seen` latches once it was true: a false before that is "no data yet" (spec decision 3), and
/// after it "lost", with the last value kept.
fn shown(v: Value, up: Option<bool>, seen: &mut bool) -> (Option<f64>, StatusCode) {
    *seen |= up == Some(true);
    let x = match v {
        Value::Analog(x) => (x * 1000.0).round() / 1000.0,
        Value::Binary(b) => f64::from(u8::from(b)),
    };
    match (up, *seen) {
        (Some(false), false) => (None, StatusCode::BadWaitingForInitialData),
        (Some(false), true) => (Some(x), StatusCode::BadCommunicationError),
        _ => (Some(x), StatusCode::Good),
    }
}

/// The tag value a client write of `v` becomes. Non-zero is true for a binary tag. An analog one with a register range is rounded
/// to the nearest count, a tie to the even one (spec section 6): the fep client truncates, so it then sends the count that
/// Python's `round()` sends.
fn to_tag(w: &Write, v: &Variant) -> Result<Value, StatusCode> {
    let Variant::Double(x) = *v else {
        return Err(StatusCode::BadTypeMismatch);
    };
    if !x.is_finite() {
        return Err(StatusCode::BadOutOfRange);
    }
    Ok(match (w.kind, w.range) {
        (Kind::Binary, _) => Value::Binary(x != 0.0),
        (Kind::Analog, Some((lo, hi))) => {
            let count = ((x - lo) / (hi - lo) * 65535.0)
                .round_ties_even()
                .clamp(0.0, 65535.0);
            Value::Analog(lo + count / 65535.0 * (hi - lo))
        }
        (Kind::Analog, None) => Value::Analog(x),
    })
}

/// The ledger's `by` for a client: its application name as a label.
fn by(app_name: &str) -> String {
    let by = label(app_name);
    if by.is_empty() {
        NOBODY.into()
    } else {
        by
    }
}

/// The node manager: the address space as the crate keeps it, writes into the store. It never sets a node value on a write, so
/// a subscriber sees only what the sampler copies from the read tag (spec section 9, no write blip).
struct Gateway {
    ns: NamespaceMetadata,
    store: Store,
    writes: HashMap<NodeId, Write>,
}

#[async_trait]
impl InMemoryNodeManagerImpl for Gateway {
    async fn init(&self, _: &mut AddressSpace, _: ServerContext) {}

    fn name(&self) -> &str {
        "ferrofire-opc"
    }

    fn namespaces(&self) -> Vec<NamespaceMetadata> {
        vec![self.ns.clone()]
    }

    /// Short and without an await: one store lock for each node.
    async fn write(
        &self,
        context: &RequestContext,
        address_space: &RwLock<AddressSpace>,
        nodes: &mut [&mut WriteNode],
    ) -> Result<(), StatusCode> {
        let mut space = address_space.write();
        let tree = context.type_tree.read();
        let by = by(context
            .session
            .read()
            .application_description()
            .application_name
            .text
            .as_ref());
        for n in nodes {
            let v = n.value();
            // a read-only node fails here with BadUserAccessDenied, a value that is not a Double with BadTypeMismatch
            let status = match space.validate_node_write(context, v, &*tree) {
                Ok(_) => self.put(&v.node_id, v.value.value.as_ref(), &by),
                Err(e) => e,
            };
            n.set_status(status);
        }
        Ok(())
    }
}

impl Gateway {
    fn put(&self, id: &NodeId, v: Option<&Variant>, by: &str) -> StatusCode {
        let (Some(w), Some(v)) = (self.writes.get(id), v) else {
            return StatusCode::BadNotWritable;
        };
        let stored = to_tag(w, v).map(|x| self.store.write_via(&w.tag, x, by, "opcua"));
        match stored {
            Ok(Ok(())) => StatusCode::Good,
            Ok(Err(_)) => StatusCode::BadInternalError,
            Err(e) => e,
        }
    }
}

/// The sampler's state of one node: whether its status tag was ever true, and what the address space holds.
#[derive(Default)]
struct Sampled {
    seen: bool,
    last: Option<(Option<u64>, StatusCode)>,
}

/// Copy every node whose value or status changed into the address space; the crate tells the subscribers.
fn sample(
    nm: &InMemoryNodeManager<Gateway>,
    subs: &opcua::server::SubscriptionCache,
    nodes: &[(NodeId, Point)],
    state: &mut [Sampled],
) {
    let store = &nm.inner().store;
    let now = DateTime::now();
    let mut changed = vec![];
    for ((id, p), s) in nodes.iter().zip(state.iter_mut()) {
        let Some(v) = store.get(&p.tag) else { continue };
        let up = p.status.as_ref().and_then(|t| store.get_bool(t));
        let (x, status) = shown(v, up, &mut s.seen);
        let key = Some((x.map(f64::to_bits), status));
        if s.last != key {
            s.last = key;
            let dv = DataValue {
                // a null value, not none: the crate drops the status of a node that has no value at all
                value: Some(x.map_or(Variant::Empty, Variant::Double)),
                status: Some(status),
                source_timestamp: Some(now),
                server_timestamp: Some(now),
                ..Default::default()
            };
            changed.push((id, dv));
        }
    }
    let _ = nm.set_values(subs, changed.into_iter().map(|(id, dv)| (id, None, dv)));
}

/// Why the server ended, for `fd::run` to return once the device has stopped.
static FATAL: Mutex<Option<String>> = Mutex::new(None);

pub fn take_fatal() -> Option<String> {
    FATAL.lock().unwrap_or_else(PoisonError::into_inner).take()
}

impl Server {
    async fn serve(self, store: Store, stop: CancellationToken) -> Result<(), String> {
        let (uri, points) = (self.namespace, self.nodes.clone());
        let build = move |ctx: ServerContext, space: &mut AddressSpace| {
            let index = ctx.type_tree.write().namespaces_mut().add_namespace(&uri);
            space.add_namespace(&uri, index);
            let mut writes = HashMap::new();
            for p in points {
                let id = NodeId::new(index, p.name.as_str());
                let b = VariableBuilder::new(&id, p.name.as_str(), p.name.as_str())
                    .data_type(DataTypeId::Double)
                    .organized_by(ObjectId::ObjectsFolder);
                match &p.write {
                    Some(w) => {
                        writes.insert(id.clone(), w.clone());
                        b.writable()
                    }
                    None => b,
                }
                .insert(space);
            }
            Gateway {
                ns: NamespaceMetadata {
                    namespace_uri: uri,
                    namespace_index: index,
                    ..Default::default()
                },
                store,
                writes,
            }
        };
        let (server, handle) = ServerBuilder::new_anonymous("ferrofire-opc")
            .host(self.addr.ip().to_string())
            .port(self.addr.port())
            .application_uri(APP_URI)
            .product_uri(APP_URI)
            // ponytail: None only, but the crate always opens a PKI directory (default: ./pki in the working directory)
            .pki_dir(std::env::temp_dir().join("ferrofire-opcua-pki"))
            .with_node_manager(InMemoryNodeManagerBuilder::new(build))
            .build()?;
        let nm = handle
            .node_managers()
            .get_of_type::<InMemoryNodeManager<Gateway>>()
            .ok_or("no node manager")?;
        // the namespace index is known once the server is built
        let index = nm.inner().ns.namespace_index;
        let nodes: Vec<_> = (self.nodes.into_iter())
            .map(|p| (NodeId::new(index, p.name.as_str()), p))
            .collect();
        let mut state: Vec<Sampled> = nodes.iter().map(|_| Sampled::default()).collect();
        let subs = handle.subscriptions().clone();
        sample(&nm, &subs, &nodes, &mut state); // before the first client: no node is ever served unsampled
        let mut run = tokio::spawn(server.run());
        let mut tick = tokio::time::interval(SAMPLE);
        loop {
            tokio::select! {
                r = &mut run => return r.map_err(|e| e.to_string())?.map_err(|e| e.to_string()),
                _ = stop.cancelled() => break,
                _ = tick.tick() => sample(&nm, &subs, &nodes, &mut state),
            }
        }
        handle.token().cancel();
        run.await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())
    }
}

impl Module for Server {
    fn parse(node: Node, tags: &mut Tags, opts: &Opts) -> Result<Self, ConfigError> {
        let ep = text(node, "endpoint").unwrap_or_else(|| DEFAULT_ENDPOINT.into());
        let addr = super::super::net::tcp(&ep).map_err(ConfigError)?;
        let namespace = text(node, "namespace-uri").unwrap_or_else(|| DEFAULT_NAMESPACE.into());
        if namespace == APP_URI {
            return Err(ConfigError(format!(
                "<namespace-uri> must not be {APP_URI}, the server's own URI"
            )));
        }
        let mut nodes = vec![];
        for n in node.children().filter(|c| c.has_tag_name("node")) {
            nodes.extend(point(n, tags, opts)?);
        }
        Ok(Server {
            addr,
            namespace,
            nodes,
        })
    }

    /// A server that fails (no bind) stops the device, and `fd::run` returns the error: a gateway with no server must exit, so
    /// that a supervisor restarts it.
    async fn run(self, store: Store, stop: CancellationToken) {
        if let Err(e) = self.serve(store, stop.clone()).await {
            *FATAL.lock().unwrap_or_else(PoisonError::into_inner) =
                Some(format!("opcua-server: {e}"));
            stop.cancel();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(inner: &str, strict: bool) -> Result<Server, ConfigError> {
        let xml = format!("<opcua-server>{inner}</opcua-server>");
        let doc = roxmltree::Document::parse(&xml).unwrap();
        let mut tags = Tags::default();
        tags.add_internal("a", Kind::Analog).unwrap();
        tags.add_internal("c", Kind::Binary).unwrap();
        tags.add_internal("up", Kind::Binary).unwrap();
        let opts = Opts {
            strict,
            ..Opts::default()
        };
        Server::parse(doc.root_element(), &mut tags, &opts)
    }

    fn w(kind: Kind, range: Option<(f64, f64)>) -> Write {
        Write {
            tag: "t".into(),
            kind,
            range,
        }
    }

    #[test]
    fn defaults_and_a_full_node() {
        let s = parse(
            "<node><tag>a</tag><write-tag>a</write-tag><status-tag>up</status-tag><min-value>-600</min-value><max-value>1800</max-value></node><node><tag>c</tag></node><node><name>r.status</name><tag>up</tag></node>",
            true,
        )
        .unwrap();
        assert_eq!(s.addr.to_string(), "0.0.0.0:4840");
        assert_eq!(s.namespace, "urn:waterway:opc");
        assert_eq!(
            s.nodes,
            [
                Point {
                    name: "a".into(),
                    tag: "a".into(),
                    write: Some(Write {
                        tag: "a".into(),
                        kind: Kind::Analog,
                        range: Some((-600.0, 1800.0))
                    }),
                    status: Some("up".into()),
                },
                Point {
                    name: "c".into(),
                    tag: "c".into(),
                    write: None,
                    status: None
                },
                Point {
                    name: "r.status".into(),
                    tag: "up".into(),
                    write: None,
                    status: None
                },
            ]
        );
    }

    #[test]
    fn endpoint_namespace_and_a_write_tag_of_its_own_kind() {
        let s = parse(
            "<endpoint>tcp://127.0.0.1:5000</endpoint><namespace-uri>urn:x</namespace-uri><node><tag>a</tag><write-tag>c</write-tag><max-value>1</max-value></node>",
            true,
        )
        .unwrap();
        assert_eq!(
            (s.addr.to_string().as_str(), s.namespace.as_str()),
            ("127.0.0.1:5000", "urn:x")
        );
        let w = s.nodes[0].write.as_ref().unwrap();
        assert_eq!(
            (w.kind, w.range),
            (Kind::Binary, None),
            "one bound alone is no range"
        );
    }

    #[test]
    fn unknown_tags_are_skipped_or_refused_under_strict() {
        let s = parse(
            "<node><tag>x</tag></node><node><tag>a</tag><write-tag>y</write-tag><status-tag>z</status-tag></node>",
            false,
        )
        .unwrap();
        assert_eq!(
            s.nodes,
            [Point {
                name: "a".into(),
                tag: "a".into(),
                write: None,
                status: None
            }]
        );
        let e = parse("<node><tag>x</tag></node>", true).err().unwrap();
        assert!(e.0.contains("unknown tag `x` skipped"), "{e}");
    }

    #[test]
    fn bad_elements_are_errors() {
        for (inner, want) in [
            ("<node></node>", "<node> has no <tag>"),
            ("<endpoint>udp://1.2.3.4:5</endpoint>", "tcp:// only"),
            (
                "<namespace-uri>urn:ferrofire:opc</namespace-uri>",
                "must not be urn:ferrofire:opc",
            ),
            (
                "<node><tag>a</tag><status-tag>a</status-tag></node>",
                "needs Binary",
            ),
            (
                "<node><tag>a</tag><write-tag>a</write-tag><min-value>x</min-value></node>",
                "not a valid number",
            ),
        ] {
            let e = parse(inner, false).err().unwrap();
            assert!(e.0.contains(want), "{inner}: {e}");
        }
    }

    #[test]
    fn quality_waits_for_the_first_answer_then_keeps_the_last_value() {
        let mut seen = false;
        let v = Value::Analog(1.23449);
        assert_eq!(
            shown(v, Some(false), &mut seen),
            (None, StatusCode::BadWaitingForInitialData)
        );
        assert_eq!(
            shown(v, Some(true), &mut seen),
            (Some(1.234), StatusCode::Good)
        );
        assert_eq!(
            shown(Value::Analog(2.0005), Some(false), &mut seen),
            (Some(2.001), StatusCode::BadCommunicationError)
        );
        assert_eq!(shown(v, Some(true), &mut seen).1, StatusCode::Good);
        let mut fresh = false;
        assert_eq!(
            shown(Value::Binary(true), None, &mut fresh),
            (Some(1.0), StatusCode::Good),
            "no status tag: always good"
        );
        assert!(!fresh);
        assert_eq!(shown(Value::Binary(false), None, &mut fresh).0, Some(0.0));
    }

    #[test]
    fn a_write_is_rounded_to_the_nearest_register_count() {
        let r = w(Kind::Analog, Some((0.0, 1000.0)));
        let count = |x: f64| match to_tag(&r, &Variant::Double(x)).unwrap() {
            // what the fep client sends: `key` truncates after adding a hair
            Value::Analog(v) => ((v * 65.535) + 1e-6) as u16,
            v => panic!("{v:?}"),
        };
        assert_eq!(count(0.012), 1, "0.786 counts: truncation would send 0");
        assert_eq!(count(0.007), 0);
        assert_eq!(
            count(700.0),
            45874,
            "a tie (45874.5) goes to even, as Python round()"
        );
        assert_eq!(count(800.0), 52428, "52428.0");
        assert_eq!((count(250.0), count(1000.0)), (16384, 65535));
        assert_eq!((count(-5.0), count(2000.0)), (0, 65535), "clamped");
        let off = w(Kind::Analog, Some((-600.0, 1800.0)));
        assert_eq!(
            to_tag(&off, &Variant::Double(-600.0)),
            Ok(Value::Analog(-600.0))
        );
        let Ok(Value::Analog(x)) = to_tag(&off, &Variant::Double(0.02)) else {
            panic!()
        };
        assert!((x - 0.009155413).abs() < 1e-6, "{x}");
    }

    #[test]
    fn other_writes() {
        let d = |x| Variant::Double(x);
        assert_eq!(
            to_tag(&w(Kind::Analog, None), &d(0.0123)),
            Ok(Value::Analog(0.0123))
        );
        let coil = w(Kind::Binary, None);
        assert_eq!(to_tag(&coil, &d(0.5)), Ok(Value::Binary(true)));
        assert_eq!(to_tag(&coil, &d(0.0)), Ok(Value::Binary(false)));
        assert_eq!(to_tag(&coil, &d(f64::NAN)), Err(StatusCode::BadOutOfRange));
        assert_eq!(
            to_tag(&coil, &d(f64::INFINITY)),
            Err(StatusCode::BadOutOfRange)
        );
        assert_eq!(
            to_tag(&coil, &Variant::Int32(1)),
            Err(StatusCode::BadTypeMismatch)
        );
    }

    #[test]
    fn by_is_the_application_name_as_a_label() {
        assert_eq!(by("UaExpert"), "UaExpert");
        assert_eq!(by("Pure Python Async. Client"), "PurePythonAsync.Client");
        assert_eq!(by(""), "opcua");
        assert_eq!(by("  "), "opcua");
    }
}
