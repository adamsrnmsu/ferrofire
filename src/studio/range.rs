//! A SCEPTRE range as Studio sees it: the phenix scenario and topology joined by host name, plus the generated
//! `config.xml` of each field device. Nothing here opens a socket. Ingest never panics and never refuses a range for one
//! bad host: problems go to `Range::issues`.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::range_points::{self, Point};
use super::range_poll::{self, Addr, Server};
use super::range_values::{self, Shown};
use crate::model::Kind;
use crate::opc::config::{Access, PointType, Protocol, Rtu};
use crate::opc::translate::write_tag;

/// Largest file `load` reads, and largest config text a route takes.
pub const MAX_FILE: u64 = 2 * 1024 * 1024;
/// The simulators the SCEPTRE app knows. Another one is kept as a string and gets an info issue.
const SIMULATORS: [&str; 4] = ["PyPower", "Simulink", "Ferrofire", "OpenDSS"];
/// Protocol keys of a scenario host and their default ports.
const PROTOCOLS: [(&str, u16); 6] = [
    ("modbus", 502),
    ("dnp3", 20000),
    ("bacnet", 47808),
    ("iec104", 2404),
    // the key the SCEPTRE app reads
    ("iec60870-5-104", 2404),
    ("iec61850", 102),
];
const PROVIDER_PORT: u16 = 5555;
const CONTROL_PORT: u16 = 1340;
/// A topology node that injects this file is an OPC UA gateway (`ferrofire opc`).
const GATEWAY_FILE: &str = "/etc/sceptre/opc_gateway.json";
const DEFAULT_PUBLISH: &str = "udp://*;239.0.0.1:40000";
/// Scenario keys that list the hosts a role talks to.
const LINKS: [&str; 3] = ["connected_rtus", "connected_scadas", "primary"];

/// The optional `<dir>/range.yaml`: a control endpoint per host and the `reach` map (host to `address:port`) for
/// forwarded ports.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Reach {
    #[serde(default)]
    pub control: BTreeMap<String, String>,
    #[serde(default)]
    pub reach: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Issue {
    /// `error`, `warn` or `info`
    pub severity: &'static str,
    pub host: Option<String>,
    pub msg: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Iface {
    pub name: String,
    pub vlan: String,
    pub address: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Endpoints {
    /// The provider REP: its own for a provider, its provider's for a field device.
    pub rep: Option<String>,
    /// The datagram endpoint a field device should listen on (`*` replaced by its mgmt address).
    pub publish: Option<String>,
    /// `(protocol, tcp://ip:port)`
    pub protocols: Vec<(String, String)>,
    pub control: Option<String>,
}

/// What a field device `config.xml` says.
#[derive(Debug, Clone, Default, Serialize)]
pub struct NodeConfig {
    pub path: String,
    /// SHA-256 of the text as held. It stands for the file only in a range with no directory.
    #[serde(skip)]
    pub sha256: String,
    /// The `<input>` points (what the device reads from the provider).
    pub tags: Vec<String>,
    /// The `<output>` points (what the device writes to the provider).
    pub outputs: Vec<String>,
    pub input_endpoint: Option<String>,
    pub output_endpoint: Option<String>,
    /// `(element, endpoint)` of each `<comms>` child
    pub comms: Vec<(String, String)>,
    /// The point maps of its protocol servers, for the poll and the value rules.
    #[serde(skip)]
    pub servers: Vec<Server>,
    /// Tag of the device -> tag of the provider.
    #[serde(skip)]
    pub names: std::collections::HashMap<String, String>,
    /// It has `<logic>` or a `<ladder>` program: it can write provider tags that no operator wrote.
    pub control_logic: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct RNode {
    pub host: String,
    pub role: String,
    pub os: String,
    pub ifaces: Vec<Iface>,
    /// The host name of this device's provider
    pub provider: Option<String>,
    pub endpoints: Endpoints,
    pub config: Option<NodeConfig>,
    /// Nobody has a reason to talk to this host, so each contact is news (`is_decoy`).
    pub decoy: bool,
    /// The points derived from the scenario and the infrastructure table. They exist before any `config.xml` does.
    pub points: Vec<Point>,
}

#[derive(Debug, Clone, Serialize)]
pub struct REdge {
    pub from: String,
    pub to: String,
    /// `provider` or `connected`
    pub kind: &'static str,
}

/// One write point of a gateway, and the tag of the RTU that its writes end up in.
#[derive(Debug, Clone, PartialEq)]
pub struct Route {
    pub gateway: String,
    /// The gateway tag that a client write goes to.
    pub tag: String,
    pub rtu: String,
    /// How the write reaches the RTU, as its ledger says it: `modbus` or `dnp3`.
    pub via: &'static str,
    pub point: String,
    /// `None` for a point that is no register.
    pub scale: Option<Scales>,
}

/// An RTU of a gateway file, and the host that it is.
#[derive(Debug, Clone)]
pub struct Polled {
    pub gateway: String,
    pub rtu: Rtu,
    pub host: String,
}

/// `(min, max)` of a register in the gateway file and in the RTU config.
pub type Scales = [(f64, f64); 2];

#[derive(Debug, Clone, Default, Serialize)]
pub struct Range {
    pub name: String,
    pub nodes: Vec<RNode>,
    pub edges: Vec<REdge>,
    pub issues: Vec<Issue>,
    pub reach: Reach,
    /// What the gateways of the range can write, for the source of a write.
    #[serde(skip)]
    pub routes: Vec<Route>,
    /// The RTUs that the gateways of the range poll.
    #[serde(skip)]
    pub polled: Vec<Polled>,
    /// What a run of the provider model showed, or why it did not load; `None` when the range has no model file.
    #[serde(skip)]
    pub shown: Option<Result<Shown, String>>,
    /// What depends on what in the model of the provider, when the range directory has it.
    #[serde(skip)]
    pub deps: Option<std::sync::Arc<crate::model::Deps>>,
    /// The directory `load` read; `None` for a range from text (a POST).
    #[serde(skip)]
    pub dir: Option<PathBuf>,
    /// Host -> the file a push writes: `push:` of `<dir>/range.yaml`, made absolute. Only `load` fills it, so a range
    /// from a POST never has one: no request can name a path.
    #[serde(skip)]
    pub push: BTreeMap<String, PathBuf>,
}

// ---- the files -------------------------------------------------------------------------------------------------

#[derive(Deserialize, Default)]
struct Doc {
    #[serde(default)]
    kind: String,
    #[serde(default)]
    metadata: DocMeta,
    #[serde(default)]
    spec: Spec,
}

#[derive(Deserialize, Default)]
struct DocMeta {
    #[serde(default)]
    name: String,
    #[serde(default)]
    annotations: BTreeMap<String, String>,
}

#[derive(Deserialize, Default)]
struct Spec {
    #[serde(default)]
    apps: Vec<App>,
    #[serde(default)]
    nodes: Vec<TNode>,
}

#[derive(Deserialize, Default)]
struct App {
    #[serde(default)]
    name: String,
    #[serde(default)]
    hosts: Vec<SHost>,
}

#[derive(Deserialize, Default)]
struct SHost {
    #[serde(default)]
    hostname: String,
    #[serde(default)]
    metadata: BTreeMap<String, serde_json::Value>,
}

#[derive(Deserialize, Default)]
struct TNode {
    #[serde(default)]
    general: General,
    #[serde(default)]
    hardware: Hardware,
    #[serde(default)]
    network: Network,
    #[serde(default)]
    injections: Vec<Inject>,
    #[serde(default)]
    labels: Option<BTreeMap<String, serde_json::Value>>,
}

#[derive(Deserialize, Default)]
struct Inject {
    #[serde(default)]
    src: String,
    #[serde(default)]
    dst: String,
}

/// The `src` of the gateway file a node injects: Some for an OPC UA gateway.
fn gateway_src(t: &TNode) -> Option<&str> {
    let i = t.injections.iter().find(|i| i.dst == GATEWAY_FILE)?;
    Some(i.src.as_str())
}

#[derive(Deserialize, Default)]
struct General {
    #[serde(default)]
    hostname: String,
}

#[derive(Deserialize, Default)]
struct Hardware {
    #[serde(default)]
    os_type: String,
}

#[derive(Deserialize, Default)]
struct Network {
    #[serde(default)]
    interfaces: Vec<TIface>,
}

#[derive(Deserialize, Default)]
struct TIface {
    #[serde(default)]
    name: String,
    #[serde(default)]
    vlan: String,
    #[serde(default)]
    address: String,
    #[serde(default, rename = "type")]
    kind: String,
}

fn parse_doc(text: &str) -> Result<Doc, String> {
    if text.len() as u64 > MAX_FILE {
        return Err("file is over 2 MiB".into());
    }
    serde_saphyr::from_str(text).map_err(|e| e.to_string())
}

pub(super) fn name_ok(host: &str) -> bool {
    !host.starts_with('.')
        && !host.is_empty()
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

fn text_of<'a>(m: &'a BTreeMap<String, serde_json::Value>, key: &str) -> Option<&'a str> {
    m.get(key)?.as_str()
}

/// The host names a metadata value lists: a string or a list of strings.
fn names_of(v: &serde_json::Value) -> Vec<&str> {
    match v {
        serde_json::Value::String(s) => vec![s.as_str()],
        serde_json::Value::Array(a) => a.iter().filter_map(|x| x.as_str()).collect(),
        _ => vec![],
    }
}

// ---- config.xml ------------------------------------------------------------------------------------------------

fn child<'a, 'i>(n: roxmltree::Node<'a, 'i>, name: &str) -> Option<roxmltree::Node<'a, 'i>> {
    n.children().find(|c| c.has_tag_name(name))
}

fn text(n: Option<roxmltree::Node>) -> Option<String> {
    Some(n?.text()?.trim().to_string())
}

/// `(endpoint, point names)` of an `<input>` or `<output>` section.
fn section(fd: roxmltree::Node, name: &str) -> (Option<String>, Vec<String>) {
    let Some(sec) = child(fd, name) else {
        return (None, vec![]);
    };
    let names = sec
        .children()
        .filter(|p| p.has_tag_name("analog") || p.has_tag_name("binary"))
        .filter_map(|p| text(child(p, "name")))
        .collect();
    (text(child(sec, "endpoint")), names)
}

fn parse_config(path: &str, xml: &str) -> Result<NodeConfig, String> {
    if xml.len() as u64 > MAX_FILE {
        return Err("file is over 2 MiB".into());
    }
    let doc = roxmltree::Document::parse(xml).map_err(|e| e.to_string())?;
    let fd = child(doc.root_element(), "field-device").ok_or("no <field-device> element")?;
    let (input_endpoint, tags) = section(fd, "input");
    let (output_endpoint, outputs) = section(fd, "output");
    let comms = child(fd, "comms")
        .map(|c| {
            c.children()
                .filter(|e| e.is_element())
                .filter_map(|e| {
                    Some((e.tag_name().name().to_string(), text(child(e, "endpoint"))?))
                })
                .collect()
        })
        .unwrap_or_default();
    let servers = child(fd, "comms")
        .map(range_poll::servers)
        .unwrap_or_default();
    Ok(NodeConfig {
        control_logic: text(child(fd, "logic")).is_some_and(|l| !l.is_empty())
            || child(fd, "ladder").is_some(),
        servers,
        names: (crate::fd::config::aliases(xml)).map_or_else(|_| Default::default(), |a| a.points),
        path: path.into(),
        sha256: crate::watch::hex(xml.as_bytes()),
        tags,
        outputs,
        input_endpoint,
        output_endpoint,
        comms,
    })
}

// ---- ingest ----------------------------------------------------------------------------------------------------

struct Ctx {
    issues: Vec<Issue>,
    /// `Some(allow_loopback)` for a range that came from a POST: its addresses are screened by class. None for files on disk.
    screen: Option<bool>,
    /// `(gateway, RTU)` of each RTU a gateway file names: they become edges and routes once every node is known.
    rtus: Vec<(String, Rtu)>,
}

impl Ctx {
    fn add(&mut self, severity: &'static str, host: Option<&str>, msg: impl Into<String>) {
        self.issues.push(Issue {
            severity,
            host: host.map(String::from),
            msg: msg.into(),
        });
    }
}

fn ifaces(n: &TNode) -> Vec<Iface> {
    n.network
        .interfaces
        .iter()
        .map(|i| Iface {
            name: i.name.clone(),
            vlan: i.vlan.clone(),
            address: i.address.clone(),
        })
        .collect()
}

fn mgmt(n: &TNode) -> Option<&TIface> {
    let is =
        |i: &&TIface| i.vlan.eq_ignore_ascii_case("mgmt") || i.name.eq_ignore_ascii_case("mgmt");
    n.network.interfaces.iter().find(is)
}

/// The first non-serial interface whose vlan is not `mgmt`: where a field device serves its protocols.
fn protocol_iface(n: &TNode) -> Option<&TIface> {
    n.network.interfaces.iter().find(|i| {
        i.kind != "serial" && !i.vlan.eq_ignore_ascii_case("mgmt") && !i.address.is_empty()
    })
}

type Hosts<'a> = BTreeMap<&'a str, &'a SHost>;

/// Join a scenario text and a topology text. `configs` maps a host to its `config.xml` text.
pub fn load_text(
    scenario: &str,
    topology: &str,
    configs: &BTreeMap<String, String>,
    reach: &Reach,
) -> Range {
    load_with(scenario, topology, configs, reach, None)
}

/// `load_text` for a POST: Studio dials every address of the range, so loopback (only with `allow_loopback`), link-local,
/// unspecified and multicast addresses are errors and are dropped.
pub fn load_posted(
    scenario: &str,
    topology: &str,
    configs: &BTreeMap<String, String>,
    reach: &Reach,
    allow_loopback: bool,
) -> Range {
    load_with(scenario, topology, configs, reach, Some(allow_loopback))
}

fn load_with(
    scenario: &str,
    topology: &str,
    configs: &BTreeMap<String, String>,
    reach: &Reach,
    screen: Option<bool>,
) -> Range {
    let mut cx = Ctx {
        issues: vec![],
        screen,
        rtus: vec![],
    };
    let reach = &clean_reach(reach, &mut cx);
    let Some((sc, mut tp)) = parse_pair(scenario, topology, &mut cx) else {
        return Range {
            issues: cx.issues,
            reach: reach.clone(),
            ..Range::default()
        };
    };
    check_docs(&sc, &tp, &mut cx);
    clean_addresses(&mut tp, &mut cx);
    let hosts: Hosts = sc
        .spec
        .apps
        .iter()
        .filter(|a| a.name == "sceptre")
        .flat_map(|a| &a.hosts)
        .map(|h| (h.hostname.as_str(), h))
        .collect();
    let mut nodes = build_nodes(&tp, &hosts, configs, reach, &mut cx);
    for h in hosts
        .keys()
        .filter(|h| !nodes.iter().any(|n| n.host == **h))
    {
        cx.add("warn", Some(h), "scenario host is not in the topology");
    }
    let by_host: BTreeMap<&str, &RNode> = nodes.iter().map(|n| (n.host.as_str(), n)).collect();
    let derived = derive(&nodes, &by_host, &hosts, &tp);
    let mut edges = build_edges(&hosts, &by_host, &mut cx);
    let (links, routes, polled) = gateway_links(&nodes, &mut cx);
    edges.extend(links);
    for (n, (rep, publish)) in nodes.iter_mut().zip(derived) {
        n.endpoints.rep = n.endpoints.rep.take().or(rep);
        n.endpoints.publish = publish;
    }
    Range {
        name: tp.metadata.name.clone(),
        nodes,
        edges,
        issues: cx.issues,
        reach: reach.clone(),
        routes,
        polled,
        shown: None,
        deps: None,
        dir: None,
        push: BTreeMap::new(),
    }
}

/// Parse both documents; on any failure record each error and return None.
fn parse_pair(scenario: &str, topology: &str, cx: &mut Ctx) -> Option<(Doc, Doc)> {
    match (parse_doc(scenario), parse_doc(topology)) {
        (Ok(s), Ok(t)) => Some((s, t)),
        (s, t) => {
            for (what, r) in [("scenario", s.err()), ("topology", t.err())] {
                if let Some(e) = r {
                    cx.add("error", None, format!("{what}: {e}"));
                }
            }
            None
        }
    }
}

/// A range can come from a POST, and its addresses become the sockets Studio opens: each must be an IP address.
/// A bad address is an error and is dropped, so no endpoint is built from it.
fn clean_addresses(tp: &mut Doc, cx: &mut Ctx) {
    for t in &mut tp.spec.nodes {
        let host = t.general.hostname.clone();
        for i in t.network.interfaces.iter_mut() {
            if let Some(why) = bad_address(&i.address, cx) {
                cx.add("error", Some(&host), format!("interface {}: {why}", i.name));
                i.address.clear();
            }
        }
    }
}

fn bad_address(address: &str, cx: &Ctx) -> Option<String> {
    if address.is_empty() {
        return None;
    }
    match address.parse::<std::net::IpAddr>() {
        Err(_) => Some(format!("`{address}` is not an IP address")),
        Ok(ip) => refused(ip, cx).map(|c| format!("`{address}` is a {c} address")),
    }
}

/// The class of `ip` that a POSTed range may not make Studio dial. Loopback passes when the operator allowed it.
fn refused(ip: std::net::IpAddr, cx: &Ctx) -> Option<&'static str> {
    let allow_loopback = cx.screen?;
    // `::ffff:127.0.0.1` is loopback too
    let ip = ip.to_canonical();
    let link_local = match ip {
        std::net::IpAddr::V4(a) => a.is_link_local(),
        std::net::IpAddr::V6(a) => a.segments()[0] & 0xffc0 == 0xfe80,
    };
    [
        (ip.is_loopback() && !allow_loopback, "loopback"),
        (link_local, "link-local"),
        (ip.is_unspecified(), "unspecified"),
        (ip.is_multicast(), "multicast"),
    ]
    .into_iter()
    .find_map(|(hit, name)| hit.then_some(name))
}

/// `range.yaml` values are dialed too: a control endpoint is `tcp://<ip>:<port>`, a reach value `<ip>:<port>`.
/// A bad one is an error and is dropped.
fn clean_reach(reach: &Reach, cx: &mut Ctx) -> Reach {
    let mut keep = |m: &BTreeMap<String, String>, ep: fn(&str) -> String| {
        let mut ok = BTreeMap::new();
        for (h, v) in m {
            let checked = super::range_live::tcp_ip(&ep(v)).and_then(|sa| {
                refused(sa.ip(), cx).map_or(Ok(()), |c| Err(format!("{v} is a {c} address")))
            });
            match checked {
                Ok(()) => ok.insert(h.clone(), v.clone()),
                Err(e) => {
                    cx.add("error", Some(h), format!("range.yaml: {e}"));
                    None
                }
            };
        }
        ok
    };
    Reach {
        control: keep(&reach.control, |v| v.to_string()),
        reach: keep(&reach.reach, |v| format!("tcp://{v}")),
    }
}

fn check_docs(sc: &Doc, tp: &Doc, cx: &mut Ctx) {
    if sc.kind != "Scenario" {
        cx.add(
            "error",
            None,
            format!("scenario file has kind `{}`", sc.kind),
        );
    }
    if tp.kind != "Topology" {
        cx.add(
            "error",
            None,
            format!("topology file has kind `{}`", tp.kind),
        );
    }
    if let Some(t) = sc.metadata.annotations.get("topology") {
        if *t != tp.metadata.name {
            cx.add(
                "warn",
                None,
                format!("scenario wants topology `{t}`, got `{}`", tp.metadata.name),
            );
        }
    }
}

fn build_nodes(
    tp: &Doc,
    hosts: &Hosts,
    configs: &BTreeMap<String, String>,
    reach: &Reach,
    cx: &mut Ctx,
) -> Vec<RNode> {
    let mut nodes = vec![];
    let mut seen_ip: BTreeMap<String, String> = BTreeMap::new();
    for t in &tp.spec.nodes {
        let host = t.general.hostname.as_str();
        if !name_ok(host) {
            cx.add(
                "warn",
                None,
                format!("host name `{host}` is skipped: it must match [A-Za-z0-9._-]+"),
            );
            continue;
        }
        note_dup_addresses(t, &mut seen_ip, cx);
        nodes.push(node(
            t,
            hosts.get(host).copied(),
            configs.get(host),
            reach,
            cx,
        ));
    }
    nodes
}

/// Warn when an interface address was already seen on another host.
fn note_dup_addresses(t: &TNode, seen_ip: &mut BTreeMap<String, String>, cx: &mut Ctx) {
    let host = t.general.hostname.as_str();
    for i in t
        .network
        .interfaces
        .iter()
        .filter(|i| !i.address.is_empty())
    {
        if let Some(other) = seen_ip.insert(i.address.clone(), host.into()) {
            cx.add(
                "warn",
                Some(host),
                format!("address {} is also on `{other}`", i.address),
            );
        }
    }
}

/// The provider REP and the datagram endpoint of each device come from its provider.
fn derive(
    nodes: &[RNode],
    by_host: &BTreeMap<&str, &RNode>,
    hosts: &Hosts,
    tp: &Doc,
) -> Vec<(Option<String>, Option<String>)> {
    nodes
        .iter()
        .map(|n| {
            let p = n.provider.as_deref().and_then(|p| by_host.get(p)).copied();
            let rep = p.and_then(|p| p.endpoints.rep.clone());
            let publish = p
                .and_then(|p| hosts.get(p.host.as_str()))
                .map(|h| text_of(&h.metadata, "publish_endpoint").unwrap_or(DEFAULT_PUBLISH))
                .zip(mgmt_ip(tp, &n.host))
                .map(|(e, ip)| e.replace('*', ip));
            (rep, publish)
        })
        .collect()
}

fn build_edges(hosts: &Hosts, by_host: &BTreeMap<&str, &RNode>, cx: &mut Ctx) -> Vec<REdge> {
    let mut edges = vec![];
    for h in hosts
        .values()
        .filter(|h| by_host.contains_key(h.hostname.as_str()))
    {
        for (key, kind) in [("provider", "provider"), ("server_hostname", "provider")]
            .into_iter()
            .chain(LINKS.map(|k| (k, "connected")))
        {
            for to in h.metadata.get(key).map(names_of).unwrap_or_default() {
                match by_host.contains_key(to) {
                    true => edges.push(REdge {
                        from: h.hostname.clone(),
                        to: to.into(),
                        kind,
                    }),
                    false => cx.add(
                        "warn",
                        Some(&h.hostname),
                        format!("{key} `{to}` is not a host"),
                    ),
                }
            }
        }
    }
    edges
}

/// A `connected` edge from a gateway to the host of each RTU its file names, and the routes of its writes. The RTU `host` is an
/// interface address or a host name; one that matches no node is a warning.
fn gateway_links(nodes: &[RNode], cx: &mut Ctx) -> (Vec<REdge>, Vec<Route>, Vec<Polled>) {
    let (mut edges, mut routes, mut polled) = (vec![], vec![], vec![]);
    for (gw, rtu) in std::mem::take(&mut cx.rtus) {
        // `Config::parse` refuses an empty host, so an interface with a refused (cleared) address never matches
        let at = &rtu.host;
        let to =
            (nodes.iter()).find(|n| n.host == *at || n.ifaces.iter().any(|i| i.address == *at));
        match to {
            Some(n) => {
                routes.extend(routes_of(&gw, &rtu, n));
                edges.push(REdge {
                    from: gw.clone(),
                    to: n.host.clone(),
                    kind: "connected",
                });
                polled.push(Polled {
                    gateway: gw,
                    rtu,
                    host: n.host.clone(),
                });
            }
            None => cx.add(
                "warn",
                Some(&gw),
                format!("opc_gateway.json: rtu host `{at}` is not in the topology"),
            ),
        }
    }
    (edges, routes, polled)
}

/// Whether `rtu` of a gateway file is served by `s`, by the protocol, the port and the link address.
pub(crate) fn serves(s: &Server, rtu: &Rtu) -> bool {
    let protocol = match rtu.protocol {
        Protocol::Modbus => s.element == range_poll::MODBUS,
        Protocol::Dnp3 => s.element == "dnp3-server" && s.link == rtu.outstation,
    };
    protocol && s.port == Some(rtu.port)
}

/// The point that a gateway file names, as a `config.xml` has it.
pub(crate) fn addr_of(a: Access) -> Addr {
    use PointType::*;
    match a.kind {
        DiscreteInput => (Kind::Binary, false, a.address),
        Coil => (Kind::Binary, true, a.address),
        InputRegister | AnalogInput => (Kind::Analog, false, a.address),
        HoldingRegister | AnalogOutput => (Kind::Analog, true, a.address),
    }
}

/// The name of a protocol in the ledger of an RTU.
fn via(p: Protocol) -> &'static str {
    if p == Protocol::Dnp3 {
        "dnp3"
    } else {
        "modbus"
    }
}

/// The writes of `gateway` to `rtu` that a server of `n` takes, by its `config.xml`.
fn routes_of(gateway: &str, rtu: &Rtu, n: &RNode) -> Vec<Route> {
    let mut routes = vec![];
    for s in (n.config.iter().flat_map(|c| &c.servers)).filter(|s| serves(s, rtu)) {
        for (tag, w) in (rtu.points.iter()).filter_map(|p| write_tag(p).zip(p.write)) {
            routes.extend(lands(s, rtu, w).map(|(point, scale)| Route {
                gateway: gateway.into(),
                tag,
                rtu: n.host.clone(),
                via: via(rtu.protocol),
                point,
                scale,
            }));
        }
    }
    routes
}

/// The tag of server `s` that a write to `w` ends up in, and `Route::scale`. A register with no usable range has no value to
/// compare, so it gives no route.
fn lands(s: &Server, rtu: &Rtu, w: Access) -> Option<(String, Option<Scales>)> {
    let at = addr_of(w);
    let (_, tag) = s.points.iter().find(|(a, _)| *a == at)?;
    let scale = match w.kind {
        PointType::HoldingRegister => Some([rtu.scale, *s.ranges.get(&at)?]),
        _ => None,
    };
    Some((tag.clone(), scale))
}

impl Range {
    /// The protocols that the gateways speak with `host`. Empty when no gateway file names it.
    pub(super) fn spoken(&self, host: &str) -> Vec<&'static str> {
        let to = self.polled.iter().filter(|p| p.host == host);
        to.map(|p| via(p.rtu.protocol)).collect()
    }
}

fn mgmt_ip<'a>(tp: &'a Doc, host: &str) -> Option<&'a str> {
    let n = tp.spec.nodes.iter().find(|n| n.general.hostname == host)?;
    Some(mgmt(n)?.address.as_str()).filter(|a| !a.is_empty())
}

fn node(
    t: &TNode,
    s: Option<&SHost>,
    config: Option<&String>,
    reach: &Reach,
    cx: &mut Ctx,
) -> RNode {
    let host = t.general.hostname.as_str();
    let meta = s.map(|s| &s.metadata);
    let role = role_of(t, meta);
    let mut endpoints = Endpoints::default();
    if role == "provider" {
        endpoints.rep = (t.network.interfaces.first())
            .filter(|i| !i.address.is_empty())
            .map(|i| format!("tcp://{}:{PROVIDER_PORT}", i.address));
        let sim = meta.and_then(|m| text_of(m, "simulator")).unwrap_or("");
        if !SIMULATORS.contains(&sim) {
            cx.add("info", Some(host), format!("unknown simulator `{sim}`"));
        }
    }
    if role == "fd-server" {
        let port = protocol_iface(t).map(|i| i.address.clone());
        for (name, p) in PROTOCOLS
            .iter()
            .filter(|(n, _)| meta.is_some_and(|m| m.contains_key(*n)))
        {
            if let Some(ip) = &port {
                endpoints
                    .protocols
                    .push((name.to_string(), format!("tcp://{ip}:{p}")));
            }
        }
        endpoints.control = control_ep(t, reach);
    }
    let config = match role == "opc-gateway" {
        true => gateway(t, config, reach, cx, &mut endpoints),
        false => xml_config(host, config, cx),
    };
    let points = points_of(&role, meta, host, cx);
    RNode {
        host: host.into(),
        role,
        os: t.hardware.os_type.clone(),
        ifaces: ifaces(t),
        provider: meta
            .and_then(|m| text_of(m, "provider").or_else(|| text_of(m, "server_hostname")))
            .map(String::from),
        endpoints,
        config,
        decoy: is_decoy(t, meta),
        points,
    }
}

/// `labels: {decoy: "true"}` on the topology node, or `decoy: true` in the scenario metadata of the host.
fn is_decoy(t: &TNode, meta: Option<&BTreeMap<String, serde_json::Value>>) -> bool {
    let label = t.labels.as_ref().and_then(|l| l.get("decoy"));
    let mark = label.or_else(|| meta?.get("decoy"));
    mark.is_some_and(|v| *v == true || *v == "true")
}

/// The derived points of a field device. A host that cannot be derived gets a warning and no points.
fn points_of(
    role: &str,
    meta: Option<&BTreeMap<String, serde_json::Value>>,
    host: &str,
    cx: &mut Ctx,
) -> Vec<Point> {
    let Some(meta) = meta.filter(|_| role == "fd-server") else {
        return vec![];
    };
    range_points::derive(meta).unwrap_or_else(|e| {
        cx.add("warn", Some(host), format!("points: {e}"));
        vec![]
    })
}

/// A node that injects the gateway file is a gateway, whatever the scenario says; else the scenario `type`, else `plain`.
fn role_of(t: &TNode, meta: Option<&BTreeMap<String, serde_json::Value>>) -> String {
    match gateway_src(t) {
        Some(_) => "opc-gateway",
        None => meta.and_then(|m| text_of(m, "type")).unwrap_or("plain"),
    }
    .to_string()
}

fn xml_config(host: &str, xml: Option<&String>, cx: &mut Ctx) -> Option<NodeConfig> {
    match parse_config(&format!("{host}/config.xml"), xml?) {
        Ok(c) => Some(c),
        Err(e) => {
            cx.add("error", Some(host), format!("config.xml: {e}"));
            None
        }
    }
}

/// The control port of a device: from `range.yaml`, else port 1340 on its mgmt address.
fn control_ep(t: &TNode, reach: &Reach) -> Option<String> {
    reach.control.get(&t.general.hostname).cloned().or_else(|| {
        let m = mgmt(t).filter(|i| !i.address.is_empty());
        m.map(|i| format!("tcp://{}:{CONTROL_PORT}", i.address))
    })
}

/// An OPC UA gateway: its control port, and from its `opc_gateway.json` (read with the translation `ferrofire opc` runs) its
/// tags, its OPC UA port on the protocol interface and the RTUs it polls. No file: a warning, and no tags or OPC UA port.
fn gateway(
    t: &TNode,
    json: Option<&String>,
    reach: &Reach,
    cx: &mut Ctx,
    e: &mut Endpoints,
) -> Option<NodeConfig> {
    let host = t.general.hostname.as_str();
    e.control = control_ep(t, reach);
    let Some(json) = json else {
        cx.add(
            "warn",
            Some(host),
            "no opc_gateway.json: its tags and OPC UA port are unknown",
        );
        return None;
    };
    let cfg = match parse_gateway(json) {
        Ok(c) => c,
        Err(err) => {
            cx.add("error", Some(host), format!("opc_gateway.json: {err}"));
            return None;
        }
    };
    if let Some(i) = protocol_iface(t) {
        e.protocols
            .push(("opcua".into(), format!("tcp://{}:{}", i.address, cfg.port)));
    }
    let tags = crate::opc::translate::gateway_tags(&cfg);
    cx.rtus
        .extend(cfg.rtus.into_iter().map(|r| (host.to_string(), r)));
    Some(NodeConfig {
        servers: vec![],
        path: format!("{host}/opc_gateway.json"),
        tags: (tags.nodes.iter().map(|n| n.read.clone()))
            .chain(tags.status.into_iter().map(|s| s.1))
            .collect(),
        outputs: tags.nodes.into_iter().filter_map(|n| n.write).collect(),
        ..NodeConfig::default()
    })
}

fn parse_gateway(json: &str) -> Result<crate::opc::config::Config, String> {
    if json.len() as u64 > MAX_FILE {
        return Err("file is over 2 MiB".into());
    }
    let e = |e: crate::fd::config::ConfigError| {
        let e = e.to_string();
        e.strip_prefix("opc_gateway.json: ")
            .unwrap_or(&e)
            .to_string()
    };
    crate::opc::config::Config::parse(json).map_err(e)
}

/// Read a range from `dir`: the scenario and topology YAML (found by `kind`, joined by the scenario's topology
/// annotation), each field device's config, and the optional `range.yaml`. Never panics.
pub fn load(dir: &Path) -> Range {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return bad(format!("{}: cannot read the directory", dir.display()));
    };
    let (docs, reach) = read_docs(entries);
    let Some(sc) = docs.iter().find(|(_, d)| d.kind == "Scenario") else {
        return bad(format!("{}: no Scenario file", dir.display()));
    };
    let Some(tp) = pick_topology(&docs, sc) else {
        return bad(format!("{}: no Topology file", dir.display()));
    };
    let (configs, paths) = read_configs(dir, tp);
    let mut r = load_text(&sc.0, &tp.0, &configs, &reach);
    for n in &mut r.nodes {
        if let (Some(c), Some(p)) = (&mut n.config, paths.get(&n.host)) {
            c.path = p.clone();
        }
    }
    provider_model(dir, &sc.1, &configs, &mut r);
    r.dir = Some(dir.to_path_buf());
    r.push = push_paths(dir, &mut r);
    r
}

#[derive(Default, Deserialize)]
struct PushDoc {
    #[serde(default)]
    push: BTreeMap<String, PathBuf>,
}

/// The `push:` map of `<dir>/range.yaml`, for the field devices of `r`; a relative path is relative to `dir`. What it
/// cannot use becomes a range issue.
fn push_paths(dir: &Path, r: &mut Range) -> BTreeMap<String, PathBuf> {
    let text = read_small(&dir.join("range.yaml")).unwrap_or_default();
    let doc = serde_saphyr::from_str::<Option<PushDoc>>(&text);
    let doc = doc.unwrap_or_else(|e| {
        r.issues.push(Issue {
            severity: "warn",
            host: None,
            msg: format!("range.yaml: push: {e}"),
        });
        None
    });
    let mut out = BTreeMap::new();
    for (h, p) in doc.unwrap_or_default().push {
        let is_fd = |n: &RNode| matches!(n.role.as_str(), "fd-server" | "fd-client");
        if !r.nodes.iter().any(|n| n.host == h && is_fd(n)) {
            r.issues.push(Issue {
                severity: "warn",
                host: Some(h),
                msg: "range.yaml: push: not a field device, ignored".into(),
            });
        } else if let Ok(p) = std::path::absolute(dir.join(p)) {
            out.insert(h, p);
        }
    }
    out
}

/// The model the scenario gives the provider (`model:`, a phenix path), read by its file name from `<dir>/injects`: what
/// depends on what in it, and what a run of it shows. A POSTed range reads none: a model can name files of the Studio host.
fn provider_model(dir: &Path, sc: &Doc, configs: &BTreeMap<String, String>, r: &mut Range) {
    let Some(host) = super::range_live::provider_of(r).map(|p| p.0.to_string()) else {
        return;
    };
    let mut hosts = sc.spec.apps.iter().flat_map(|a| &a.hosts);
    let src = hosts
        .find(|h| h.hostname == host)
        .and_then(|h| text_of(&h.metadata, "model"));
    let Some(name) = src.and_then(|s| Path::new(s).file_name()) else {
        return;
    };
    let injects = dir.join("injects");
    let model = read_small(&injects.join(name))
        .and_then(|y| crate::model::Model::load_in(&y, Some(&injects)));
    let mut by_time = |host: String, why: String| {
        r.issues.push(Issue {
            severity: "info",
            host: Some(host),
            msg: format!("{why}; the moved tags are listed by time only"),
        })
    };
    // device logic writes tags back to the provider, past anything the model can show
    match (logic_device(sc, &r.nodes), &model) {
        (Some(device), _) => by_time(device, "control logic".into()),
        (None, Ok(m)) => r.deps = Some(std::sync::Arc::new(m.deps())),
        (None, Err(e)) => by_time(host.clone(), format!("model: {e}")),
    }
    r.shown = Some(model.map(|m| range_values::run(&host, m, &r.nodes, configs)));
}

/// A host with control logic: `logic` in the scenario (the SCEPTRE app puts it in the config), or in its config.
fn logic_device(sc: &Doc, nodes: &[RNode]) -> Option<String> {
    let mut hosts = sc.spec.apps.iter().flat_map(|a| &a.hosts);
    let of_scenario = hosts.find(|h| h.metadata.contains_key("logic"));
    let of_config = || {
        let mut nodes = nodes.iter();
        nodes.find(|n| n.config.as_ref().is_some_and(|c| c.control_logic))
    };
    of_scenario
        .map(|h| h.hostname.clone())
        .or_else(|| of_config().map(|n| n.host.clone()))
}

fn bad(msg: String) -> Range {
    Range {
        issues: vec![Issue {
            severity: "error",
            host: None,
            msg,
        }],
        ..Range::default()
    }
}

pub(super) fn read_small(p: &Path) -> Result<String, String> {
    let meta = std::fs::metadata(p).map_err(|e| format!("{}: {e}", p.display()))?;
    let big = meta.len() > MAX_FILE;
    match big {
        true => Err(format!("{}: file is over 2 MiB", p.display())),
        false => std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display())),
    }
}

/// Every parsable YAML document in the directory (with its text), and the optional `range.yaml`.
fn read_docs(entries: std::fs::ReadDir) -> (Vec<(String, Doc)>, Reach) {
    let mut files: Vec<_> = entries
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "yaml" || e == "yml"))
        .collect();
    files.sort();
    let mut docs = vec![];
    let mut reach = Reach::default();
    for p in files {
        let Ok(t) = read_small(&p) else { continue };
        if p.file_name().is_some_and(|n| n == "range.yaml") {
            reach = serde_saphyr::from_str(&t).unwrap_or_default();
        } else if let Ok(d) = parse_doc(&t) {
            docs.push((t, d));
        }
    }
    (docs, reach)
}

/// The topology the scenario names, else the first one.
fn pick_topology<'a>(docs: &'a [(String, Doc)], sc: &(String, Doc)) -> Option<&'a (String, Doc)> {
    let want = sc.1.metadata.annotations.get("topology");
    let mut tops = docs.iter().filter(|(_, d)| d.kind == "Topology");
    let named = docs
        .iter()
        .filter(|(_, d)| d.kind == "Topology")
        .find(|(_, d)| Some(&d.metadata.name) == want);
    named.or_else(|| tops.next())
}

/// Each host's config text, and its path under `dir`: a field device's `config.xml` (its own, else the injected override), a
/// gateway's `opc_gateway.json` (its own, else the injected file by the name of its `src`).
fn read_configs(
    dir: &Path,
    tp: &(String, Doc),
) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
    let (mut configs, mut paths) = (BTreeMap::new(), BTreeMap::new());
    for t in
        tp.1.spec
            .nodes
            .iter()
            .filter(|t| name_ok(&t.general.hostname))
    {
        let h = t.general.hostname.as_str();
        if let Some((p, x)) =
            (config_paths(dir, t).into_iter()).find_map(|p| read_small(&p).ok().map(|x| (p, x)))
        {
            let shown = p.strip_prefix(dir).unwrap_or(&p).display().to_string();
            paths.insert(h.to_string(), shown);
            configs.insert(h.to_string(), x);
        }
    }
    (configs, paths)
}

/// Where the config of node `t` can be, first match wins. A `src` with no file name gives no injected path.
fn config_paths(dir: &Path, t: &TNode) -> Vec<std::path::PathBuf> {
    let h = t.general.hostname.as_str();
    match gateway_src(t) {
        Some(src) => [Some(dir.join(h).join("opc_gateway.json"))]
            .into_iter()
            .chain([Path::new(src)
                .file_name()
                .map(|f| dir.join("injects").join(f))])
            .flatten()
            .collect(),
        None => vec![
            dir.join(h).join("config.xml"),
            dir.join("injects/override").join(format!("{h}_config.xml")),
        ],
    }
}

// ---- sync diff -------------------------------------------------------------------------------------------------

/// One tag of one field device config.
#[derive(Debug, Clone)]
pub struct Tag {
    pub host: String,
    pub name: String,
}

/// What the provider serves. QUERY lists names only, so nothing here says which tags are writable.
#[derive(Debug, Clone, Default)]
pub struct Query {
    pub tags: BTreeSet<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Item {
    pub kind: &'static str,
    pub severity: &'static str,
    pub host: String,
    pub tag: String,
    pub expected: String,
    pub actual: String,
}

pub(super) fn item(
    kind: &'static str,
    severity: &'static str,
    host: &str,
    tag: &str,
    exp: &str,
    act: &str,
) -> Item {
    Item {
        kind,
        severity,
        host: host.into(),
        tag: tag.into(),
        expected: exp.into(),
        actual: act.into(),
    }
}

impl Range {
    /// Every tag of every device config.
    pub fn config_tags(&self) -> Vec<Tag> {
        self.config_tags_for(None)
    }

    /// The tags of the devices whose provider REP is `rep` (all devices when `None`).
    pub fn config_tags_for(&self, rep: Option<&str>) -> Vec<Tag> {
        self.nodes
            .iter()
            .filter(|n| rep.is_none() || n.endpoints.rep.as_deref() == rep)
            .filter_map(|n| Some((n, n.config.as_ref()?)))
            .flat_map(|(n, c)| {
                c.tags.iter().chain(&c.outputs).map(|t| Tag {
                    host: n.host.clone(),
                    name: t.clone(),
                })
            })
            .collect()
    }

    /// The name that the provider has for `tag` of the device `host`, when it is another one.
    pub(super) fn point_of(&self, host: &str, tag: &str) -> Option<&str> {
        let n = self.nodes.iter().find(|n| n.host == host)?;
        let point = n.config.as_ref()?.names.get(tag)?;
        (point != tag).then_some(point)
    }

    /// The full sync diff: the tags of the devices of the first provider against what it serves, then the endpoints of
    /// each config. ponytail: one provider is checked; `check --server` of a second one needs a rep argument.
    pub fn sync(&self, provider: &Query) -> Vec<Item> {
        let rep = super::range_live::provider_of(self).map(|p| p.1);
        let mut items = diff(&self.config_tags_for(rep), provider);
        items.extend(self.endpoint_diff());
        items
    }

    /// `output_endpoint` and `input_endpoint`: a config that does not point at the provider the range names.
    pub fn endpoint_diff(&self) -> Vec<Item> {
        let mut items = vec![];
        for n in &self.nodes {
            let Some(c) = &n.config else { continue };
            for (kind, want, got) in [
                ("output_endpoint", &n.endpoints.rep, &c.output_endpoint),
                ("input_endpoint", &n.endpoints.publish, &c.input_endpoint),
            ] {
                if let Some(w) = want.as_deref().filter(|w| Some(*w) != got.as_deref()) {
                    items.push(item(
                        kind,
                        "warn",
                        &n.host,
                        "",
                        w,
                        got.as_deref().unwrap_or("(none)"),
                    ));
                }
            }
        }
        items
    }

    /// Where Studio dials `ep`, an endpoint of the range: a `reach` address, else `ep`. The key `host` covers the REP of a
    /// provider and the control port of a host. The key `host/protocol` covers a protocol port. A forwarded port stands
    /// in for the endpoint; it never adds one.
    pub fn dial(&self, ep: &str) -> String {
        let key = self.nodes.iter().find_map(|n| {
            let e = &n.endpoints;
            let own = (n.role == "provider" && e.rep.as_deref() == Some(ep))
                || e.control.as_deref() == Some(ep);
            let proto = e.protocols.iter().find(|p| p.1 == ep);
            match (own, proto) {
                (true, _) => Some(n.host.clone()),
                (_, Some(p)) => Some(format!("{}/{}", n.host, p.0)),
                _ => None,
            }
        });
        key.and_then(|k| self.reach.reach.get(&k))
            .map_or_else(|| ep.to_string(), |v| format!("tcp://{v}"))
    }

    /// True when `items` hold an error: what `studio range check` exits 1 on.
    pub fn has_error(&self, items: &[Item]) -> bool {
        items.iter().any(|i| i.severity == "error")
            || self.issues.iter().any(|i| i.severity == "error")
    }
}

/// Compare the tags of the field device configs with what the provider serves. Pure.
/// - `missing_on_provider` (error): a config tag the provider does not serve.
/// - `provider_unmapped` (info): a provider tag no device config uses.
///
/// `read_only_output` and `unowned_output_tag` are not checked: QUERY does not say which tags are writable.
pub fn diff(config_tags: &[Tag], provider: &Query) -> Vec<Item> {
    let mut items = vec![];
    for t in config_tags
        .iter()
        .filter(|t| !provider.tags.contains(&t.name))
    {
        items.push(item(
            "missing_on_provider",
            "error",
            &t.host,
            &t.name,
            "served by the provider",
            "absent",
        ));
    }
    let used: BTreeSet<&str> = config_tags.iter().map(|t| t.name.as_str()).collect();
    for t in provider.tags.iter().filter(|t| !used.contains(t.as_str())) {
        items.push(item(
            "provider_unmapped",
            "info",
            "",
            t,
            "mapped by a device",
            "no device maps it",
        ));
    }
    items
}

// ---- health ----------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Health {
    Ok,
    Slow,
    Down,
    /// Never answered. The UI says "unreachable from Studio", not "down".
    Unreachable,
    /// A host with no ferrofire endpoint: Studio never asks it, so it is neither up nor down.
    #[serde(rename = "not_polled")]
    NotPolled,
}

/// Health from the age of the last good reply: under 2 s ok, 2 to 5 s slow, over 5 s down, none ever unreachable.
pub fn health(age: Option<Duration>) -> Health {
    match age {
        None => Health::Unreachable,
        Some(a) if a < Duration::from_secs(2) => Health::Ok,
        Some(a) if a <= Duration::from_secs(5) => Health::Slow,
        Some(_) => Health::Down,
    }
}

#[cfg(test)]
mod name_tests {
    use super::name_ok;

    #[test]
    fn dot_names_never_reach_a_path() {
        assert!(!name_ok("."));
        assert!(!name_ok(".."));
        assert!(!name_ok(".hidden"));
        assert!(name_ok("rtu-1.a_b"));
    }
}
