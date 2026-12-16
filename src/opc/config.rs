//! `opc_gateway.json` (spec section 4): the schema of the Python gateway, with its `.get()` defaults. Parsing checks every key
//! and names the RTU and point of each error. A key that nothing reads goes to `warnings`; `--strict` turns those into errors.

use crate::fd::config::ConfigError;
use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::net::ToSocketAddrs;

/// The node of an RTU that shows its status tag as 1 (answered) or 0 (lost): `ns=2;s=<rtu>.status`.
pub fn status_node(rtu: &str) -> String {
    format!("{rtu}.status")
}

type Extra = Map<String, Value>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    Modbus,
    Dnp3,
}

/// What a read or write point addresses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointType {
    InputRegister,
    HoldingRegister,
    DiscreteInput,
    Coil,
    AnalogInput,
    AnalogOutput,
}

impl PointType {
    pub fn name(self) -> &'static str {
        match self {
            Self::InputRegister => "input-register",
            Self::HoldingRegister => "holding-register",
            Self::DiscreteInput => "discrete-input",
            Self::Coil => "coil",
            Self::AnalogInput => "analog-input",
            Self::AnalogOutput => "analog-output",
        }
    }
}

impl PointType {
    /// A coil or discrete input reads as 0 or 1.
    pub fn binary(self) -> bool {
        matches!(self, Self::Coil | Self::DiscreteInput)
    }
}

const READ_MODBUS: [PointType; 4] = [
    PointType::InputRegister,
    PointType::HoldingRegister,
    PointType::DiscreteInput,
    PointType::Coil,
];
const WRITE_MODBUS: [PointType; 2] = [PointType::HoldingRegister, PointType::Coil];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Access {
    pub kind: PointType,
    pub address: u16,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Point {
    pub node: String,
    pub read: Access,
    pub write: Option<Access>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Rtu {
    pub name: String,
    pub host: String,
    pub protocol: Protocol,
    pub port: u16,
    /// Modbus unit id.
    pub unit: u8,
    /// `[lo, hi]` of a 16-bit register. Modbus only.
    pub scale: (f64, f64),
    /// DNP3 link addresses.
    pub master: u16,
    pub outstation: u16,
    pub points: Vec<Point>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    /// Listen address: the host (resolved to an IPv4 address) and port of `opc_endpoint`.
    pub host: String,
    pub port: u16,
    pub namespace_uri: String,
    pub poll_interval: f64,
    pub rtus: Vec<Rtu>,
    /// Keys that nothing reads (unknown, or for the other protocol).
    pub warnings: Vec<String>,
}

#[derive(Deserialize)]
struct RawConfig {
    opc_endpoint: Option<String>,
    namespace_uri: Option<String>,
    security: Option<Vec<String>>,
    poll_interval: Option<f64>,
    scale: Option<[f64; 2]>,
    rtus: Vec<RawRtu>,
    #[serde(flatten)]
    extra: Extra,
}

#[derive(Deserialize)]
struct RawRtu {
    name: String,
    host: String,
    protocol: Option<String>,
    port: Option<i64>,
    unit: Option<i64>,
    scale: Option<[f64; 2]>,
    master: Option<i64>,
    outstation: Option<i64>,
    points: Vec<RawPoint>,
    #[serde(flatten)]
    extra: Extra,
}

#[derive(Deserialize)]
struct RawPoint {
    node: String,
    read: RawAccess,
    write: Option<RawAccess>,
    #[serde(flatten)]
    extra: Extra,
}

#[derive(Deserialize)]
struct RawAccess {
    #[serde(rename = "type")]
    kind: String,
    address: i64,
    #[serde(flatten)]
    extra: Extra,
}

impl Config {
    pub fn parse(json: &str) -> Result<Config, ConfigError> {
        let raw: RawConfig = serde_json::from_str(json)
            .map_err(|e| ConfigError(format!("opc_gateway.json: {e}")))?;
        let mut warnings = Vec::new();
        unknown(&mut warnings, "", &raw.extra);
        check_security(raw.security)?;
        let (host, port) = endpoint(
            raw.opc_endpoint
                .as_deref()
                .unwrap_or("opc.tcp://0.0.0.0:4840"),
        )?;
        let poll_interval = poll_interval(raw.poll_interval.unwrap_or(1.0))?;
        let scale = scale(raw.scale, (0.0, 1000.0), "scale")?;
        let rtus = rtus(raw.rtus, scale, &mut warnings)?;
        Ok(Config {
            host,
            port,
            namespace_uri: raw
                .namespace_uri
                .unwrap_or_else(|| "urn:waterway:opc".into()),
            poll_interval,
            rtus,
            warnings,
        })
    }
}

fn poll_interval(secs: f64) -> Result<f64, ConfigError> {
    match secs.is_finite() && secs > 0.0 {
        true => Ok(secs),
        false => Err(ConfigError(format!(
            "poll_interval {secs} must be a number above 0"
        ))),
    }
}

fn rtus(
    raw: Vec<RawRtu>,
    scale: (f64, f64),
    warnings: &mut Vec<String>,
) -> Result<Vec<Rtu>, ConfigError> {
    if raw.is_empty() {
        return Err(ConfigError(
            "rtus is empty: the gateway needs at least one RTU".into(),
        ));
    }
    let (mut names, mut nodes) = (HashSet::new(), HashSet::new());
    let mut rtus = Vec::new();
    for r in raw {
        if !names.insert(r.name.clone()) {
            return Err(ConfigError(format!("rtu `{}` is listed twice", r.name)));
        }
        let status = status_node(&r.name);
        if !nodes.insert(status.clone()) {
            return Err(ConfigError(format!(
                "rtu `{}`: node `{status}` is defined twice: it is the status node of the RTU",
                r.name
            )));
        }
        rtus.push(rtu(r, scale, &mut nodes, warnings)?);
    }
    Ok(rtus)
}

fn unknown(warnings: &mut Vec<String>, at: &str, extra: &Extra) {
    warnings.extend(extra.keys().map(|k| format!("{at}unknown key `{k}`")));
}

/// Spec decision 2: security policy None only.
fn check_security(security: Option<Vec<String>>) -> Result<(), ConfigError> {
    match security.as_deref() {
        None => Ok(()),
        Some([s]) if s == "None" => Ok(()),
        Some(s) => Err(ConfigError(format!(
            "security {s:?} is not supported: the gateway serves security policy None only (use [\"None\"])"
        ))),
    }
}

/// `opc.tcp://host[:port]`; the port defaults to 4840.
fn endpoint(url: &str) -> Result<(String, u16), ConfigError> {
    let bad = |why: &str| ConfigError(format!("opc_endpoint `{url}` {why}"));
    let rest = url
        .strip_prefix("opc.tcp://")
        .ok_or_else(|| bad("must start with opc.tcp://"))?;
    let authority = rest.split('/').next().unwrap_or("");
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => (
            h,
            p.parse()
                .map_err(|_| bad("has a port that is not a number from 0 to 65535"))?,
        ),
        None => (authority, 4840),
    };
    if host.is_empty() {
        return Err(bad("has no host"));
    }
    // The server takes an `ip:port` only, so a host name is looked up here (an IP address needs no lookup).
    let ip = (host, port)
        .to_socket_addrs()
        .ok()
        .and_then(|mut a| a.find(|a| a.is_ipv4()))
        .ok_or_else(|| bad("has a host that does not resolve to an IPv4 address"))?;
    Ok((ip.ip().to_string(), port))
}

/// A whole number that fits `T`, `default` when absent. Names the key, which serde's own range error does not.
fn int<T: TryFrom<i64>>(raw: Option<i64>, default: T, key: &str) -> Result<T, ConfigError> {
    match raw {
        None => Ok(default),
        Some(v) => T::try_from(v).map_err(|_| ConfigError(format!("{key} {v} is out of range"))),
    }
}

fn scale(raw: Option<[f64; 2]>, default: (f64, f64), at: &str) -> Result<(f64, f64), ConfigError> {
    let [lo, hi] = raw.unwrap_or(default.into());
    match lo.is_finite() && hi.is_finite() && lo < hi {
        true => Ok((lo, hi)),
        false => Err(ConfigError(format!(
            "{at} [{lo}, {hi}] must be [lo, hi] with lo below hi"
        ))),
    }
}

fn protocol(raw: Option<&str>) -> Result<Protocol, String> {
    match raw {
        None | Some("modbus") => Ok(Protocol::Modbus),
        Some("dnp3") => Ok(Protocol::Dnp3),
        Some(p) => Err(format!("protocol `{p}` must be \"modbus\" or \"dnp3\"")),
    }
}

/// Keys of the other protocol: read by nothing, so a warning.
fn unused(warnings: &mut Vec<String>, prefix: &str, r: &RawRtu, protocol: Protocol) {
    let dnp3 = protocol == Protocol::Dnp3;
    let keys = [
        ("unit", r.unit.is_some() && dnp3),
        ("scale", r.scale.is_some() && dnp3),
        ("master", r.master.is_some() && !dnp3),
        ("outstation", r.outstation.is_some() && !dnp3),
    ];
    warnings.extend(
        keys.iter()
            .filter(|k| k.1)
            .map(|k| format!("{prefix}`{}` is not used by {protocol:?}", k.0)),
    );
}

fn rtu(
    r: RawRtu,
    top_scale: (f64, f64),
    nodes: &mut HashSet<String>,
    warnings: &mut Vec<String>,
) -> Result<Rtu, ConfigError> {
    let at = format!("rtu `{}`", r.name);
    let protocol = header(&r, &at)?;
    let prefix = format!("{at}: ");
    unknown(warnings, &prefix, &r.extra);
    unused(warnings, &prefix, &r, protocol);
    let scale = scale(r.scale, top_scale, &format!("{at}: scale"))?;
    let (port, unit, master, outstation) = links(&r, protocol, &at)?;
    let points = r
        .points
        .into_iter()
        .map(|p| point(p, protocol, &at, nodes, warnings))
        .collect::<Result<_, _>>()?;
    Ok(Rtu {
        name: r.name,
        host: r.host,
        protocol,
        port,
        unit,
        scale,
        master,
        outstation,
        points,
    })
}

/// The protocol of the RTU, after the checks that need no other key.
fn header(r: &RawRtu, at: &str) -> Result<Protocol, ConfigError> {
    let fail = |m: &str| ConfigError(format!("{at}: {m}"));
    if r.name.is_empty() || r.host.is_empty() || r.points.is_empty() {
        return Err(fail("name, host and points must not be empty"));
    }
    protocol(r.protocol.as_deref()).map_err(|m| fail(&m))
}

/// Port, Modbus unit, DNP3 master and outstation, with their defaults.
fn links(r: &RawRtu, protocol: Protocol, at: &str) -> Result<(u16, u8, u16, u16), ConfigError> {
    let key = |k: &str| format!("{at}: {k}");
    let port = if protocol == Protocol::Dnp3 {
        20000
    } else {
        502
    };
    Ok((
        int(r.port, port, &key("port"))?,
        int(r.unit, 1, &key("unit"))?,
        int(r.master, 1, &key("master"))?,
        int(r.outstation, 10, &key("outstation"))?,
    ))
}

fn point(
    p: RawPoint,
    protocol: Protocol,
    at: &str,
    nodes: &mut HashSet<String>,
    warnings: &mut Vec<String>,
) -> Result<Point, ConfigError> {
    let at = format!("{at}, node `{}`", p.node);
    if p.node.is_empty() {
        return Err(ConfigError(format!("{at}: node must not be empty")));
    }
    if !nodes.insert(p.node.clone()) {
        return Err(ConfigError(format!("{at}: node is defined twice")));
    }
    unknown(warnings, &format!("{at}: "), &p.extra);
    let (read, write) = match protocol {
        Protocol::Modbus => (&READ_MODBUS[..], &WRITE_MODBUS[..]),
        Protocol::Dnp3 => (
            &[PointType::AnalogInput][..],
            &[PointType::AnalogOutput][..],
        ),
    };
    let read = access(p.read, read, &format!("{at}: read"), warnings)?;
    let write = p
        .write
        .map(|w| access(w, write, &format!("{at}: write"), warnings))
        .transpose()?;
    Ok(Point {
        node: p.node,
        read,
        write,
    })
}

fn access(
    a: RawAccess,
    allowed: &[PointType],
    at: &str,
    warnings: &mut Vec<String>,
) -> Result<Access, ConfigError> {
    unknown(warnings, &format!("{at}: "), &a.extra);
    match allowed.iter().find(|t| t.name() == a.kind) {
        Some(&kind) => Ok(Access {
            kind,
            address: int(Some(a.address), 0, &format!("{at}: address"))?,
        }),
        None => Err(ConfigError(format!(
            "{at} type `{}` is not valid here: use {}",
            a.kind,
            allowed
                .iter()
                .map(|t| t.name())
                .collect::<Vec<_>>()
                .join(", ")
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODBUS_POINT: &str = r#"{"node":"n","read":{"type":"input-register","address":3}}"#;

    fn rtus(body: &str) -> String {
        format!(r#"{{"rtus":[{body}]}}"#)
    }

    fn one(rtu_keys: &str, points: &str) -> String {
        rtus(&format!(
            r#"{{"name":"r","host":"h",{rtu_keys}"points":[{points}]}}"#
        ))
    }

    fn err(json: &str) -> String {
        Config::parse(json).unwrap_err().0
    }

    #[test]
    fn defaults() {
        let c = Config::parse(&one("", MODBUS_POINT)).unwrap();
        assert_eq!((c.host.as_str(), c.port), ("0.0.0.0", 4840));
        assert_eq!(c.namespace_uri, "urn:waterway:opc");
        assert_eq!(c.poll_interval, 1.0);
        assert!(c.warnings.is_empty());
        let r = &c.rtus[0];
        assert_eq!(
            (r.protocol, r.port, r.unit, r.scale),
            (Protocol::Modbus, 502, 1, (0.0, 1000.0))
        );
        assert_eq!((r.master, r.outstation), (1, 10));
        let p = &r.points[0];
        assert_eq!(
            p.read,
            Access {
                kind: PointType::InputRegister,
                address: 3
            }
        );
        assert_eq!(p.write, None);
    }

    #[test]
    fn dnp3_defaults() {
        let p = r#"{"node":"n","read":{"type":"analog-input","address":1},"write":{"type":"analog-output","address":2}}"#;
        let c = Config::parse(&one(r#""protocol":"dnp3","#, p)).unwrap();
        let r = &c.rtus[0];
        assert_eq!(
            (r.protocol, r.port, r.master, r.outstation),
            (Protocol::Dnp3, 20000, 1, 10)
        );
        assert_eq!(
            r.points[0].write,
            Some(Access {
                kind: PointType::AnalogOutput,
                address: 2
            })
        );
    }

    #[test]
    fn every_key_set() {
        let json = r#"{"opc_endpoint":"opc.tcp://10.0.0.5:4850/x","namespace_uri":"urn:x","security":["None"],"poll_interval":2.5,
            "scale":[-5,5],"rtus":[
            {"name":"m","host":"h1","port":1502,"unit":7,"scale":[-600,1800],"points":[
              {"node":"a","read":{"type":"coil","address":1},"write":{"type":"holding-register","address":2}}]},
            {"name":"d","host":"h2","protocol":"dnp3","port":2,"master":3,"outstation":4,"points":[
              {"node":"b","read":{"type":"analog-input","address":5},"write":null}]}]}"#;
        let c = Config::parse(json).unwrap();
        assert_eq!(
            (
                c.host.as_str(),
                c.port,
                c.namespace_uri.as_str(),
                c.poll_interval
            ),
            ("10.0.0.5", 4850, "urn:x", 2.5)
        );
        let (m, d) = (&c.rtus[0], &c.rtus[1]);
        assert_eq!(
            (m.host.as_str(), m.port, m.unit, m.scale),
            ("h1", 1502, 7, (-600.0, 1800.0))
        );
        assert_eq!(m.points[0].write.unwrap().kind, PointType::HoldingRegister);
        assert_eq!(
            (d.protocol, d.port, d.master, d.outstation, d.scale),
            (Protocol::Dnp3, 2, 3, 4, (-5.0, 5.0))
        );
        assert!(c.warnings.is_empty());
    }

    #[test]
    fn rtu_scale_defaults_to_top_level() {
        let c = Config::parse(r#"{"scale":[0,10],"rtus":[{"name":"r","host":"h","points":[{"node":"n","read":{"type":"coil","address":0}}]}]}"#)
            .unwrap();
        assert_eq!(c.rtus[0].scale, (0.0, 10.0));
    }

    #[test]
    fn endpoint_forms() {
        let parse = |e: &str| {
            Config::parse(&format!(
                r#"{{"opc_endpoint":"{e}","rtus":[{{"name":"r","host":"h","points":[{MODBUS_POINT}]}}]}}"#
            ))
        };
        let c = parse("opc.tcp://localhost").unwrap();
        assert_eq!((c.host.as_str(), c.port), ("127.0.0.1", 4840));
        let e = parse("opc.tcp://no-such-host.invalid:4840").unwrap_err().0;
        assert!(
            e.contains("opc.tcp://no-such-host.invalid:4840") && e.contains("does not resolve"),
            "{e}"
        );
        assert!(parse("http://h:1")
            .unwrap_err()
            .0
            .contains("must start with opc.tcp://"));
        assert!(parse("opc.tcp://h:x").unwrap_err().0.contains("port"));
        assert!(parse("opc.tcp://h:70000").unwrap_err().0.contains("port"));
        assert!(parse("opc.tcp://:4840").unwrap_err().0.contains("no host"));
        assert!(parse("opc.tcp://").unwrap_err().0.contains("no host"));
    }

    #[test]
    fn top_level_errors() {
        let e = err(r#"{"rtus":[]}"#);
        assert!(e.contains("rtus is empty"), "{e}");
        assert!(err("{}").contains("missing field `rtus`"));
        assert!(err("not json").starts_with("opc_gateway.json: "));
        let p = format!(r#""rtus":[{{"name":"r","host":"h","points":[{MODBUS_POINT}]}}]"#);
        for bad in ["0", "-1"] {
            assert!(
                err(&format!(r#"{{"poll_interval":{bad},{p}}}"#)).contains("poll_interval"),
                "{bad}"
            );
        }
        for bad in ["[1000,0]", "[5,5]"] {
            assert!(
                err(&format!(r#"{{"scale":{bad},{p}}}"#)).contains("scale"),
                "{bad}"
            );
        }
        assert!(err(&format!(r#"{{"scale":[1,2,3],{p}}}"#)).contains("opc_gateway.json: "));
        let e = err(&format!(r#"{{"security":["None","Basic256Sha256"],{p}}}"#));
        assert!(e.contains("security") && e.contains("None only"), "{e}");
        assert!(err(&format!(r#"{{"security":["Basic256Sha256"],{p}}}"#)).contains("security"));
    }

    #[test]
    fn rtu_errors() {
        assert!(err(&rtus(r#"{"name":"r","points":[]}"#)).contains("missing field `host`"));
        assert!(err(&one("", "")).contains("rtu `r`: name, host and points must not be empty"));
        assert!(err(&one(r#""name2":1,"protocol":"opc","#, MODBUS_POINT))
            .contains("protocol `opc` must be"));
        assert!(err(&one(r#""port":70000,"#, MODBUS_POINT)).contains("port"));
        assert!(
            err(&one(r#""unit":256,"#, MODBUS_POINT)).contains("rtu `r`: unit 256 is out of range")
        );
        assert!(err(&one(r#""master":-1,"#, MODBUS_POINT)).contains("master -1 is out of range"));
        assert!(err(&one(r#""outstation":65536,"#, MODBUS_POINT)).contains("outstation 65536"));
        assert!(err(&one(r#""port":"x","#, MODBUS_POINT)).contains("line 1 column"));
        assert!(err(&one(r#""scale":[3,1],"#, MODBUS_POINT)).contains("rtu `r`: scale [3, 1]"));
        let e = err(&rtus(&format!(
            r#"{{"name":"","host":"h","points":[{MODBUS_POINT}]}}"#
        )));
        assert!(e.contains("name, host and points must not be empty"), "{e}");
        let e = err(&rtus(&format!(
            r#"{{"name":"r","host":"","points":[{MODBUS_POINT}]}}"#
        )));
        assert!(e.contains("name, host and points must not be empty"), "{e}");
        let two = format!(
            r#"{{"name":"r","host":"h","points":[{MODBUS_POINT}]}},{{"name":"r","host":"h","points":[{MODBUS_POINT}]}}"#
        );
        assert!(err(&rtus(&two)).contains("rtu `r` is listed twice"));
    }

    #[test]
    fn point_errors() {
        let dup = r#"{"node":"n","read":{"type":"coil","address":1}}"#;
        let e = err(&one("", &format!("{MODBUS_POINT},{dup}")));
        assert!(
            e.contains("rtu `r`, node `n`: node is defined twice"),
            "{e}"
        );
        let across = format!(
            r#"{{"rtus":[{{"name":"a","host":"h","points":[{MODBUS_POINT}]}},{{"name":"b","host":"h","points":[{MODBUS_POINT}]}}]}}"#
        );
        assert!(err(&across).contains("node is defined twice"));
        // z9mh.17: `<rtu>.status` is the status node of an RTU, before or after the point that takes its name
        let status = r#"{"node":"r.status","read":{"type":"coil","address":1}}"#;
        let e = err(&one("", status));
        assert!(
            e.contains("rtu `r`, node `r.status`: node is defined twice"),
            "{e}"
        );
        let before = format!(
            r#"{{"rtus":[{{"name":"a","host":"h","points":[{}]}},{{"name":"r","host":"h","points":[{MODBUS_POINT}]}}]}}"#,
            status
        );
        let e = err(&before);
        assert!(
            e.contains("rtu `r`: node `r.status` is defined twice"),
            "{e}"
        );
        assert!(err(&one(
            "",
            r#"{"node":"","read":{"type":"coil","address":1}}"#
        ))
        .contains("node must not be empty"));
        assert!(err(&one("", r#"{"node":"n"}"#)).contains("missing field `read`"));
        assert!(err(&one(
            "",
            r#"{"node":"n","read":{"type":"coil","address":70000}}"#
        ))
        .contains("address"));
        assert!(err(&one("", r#"{"node":"n","read":{"type":"coil"}}"#))
            .contains("missing field `address`"));
    }

    #[test]
    fn type_errors_name_the_key_and_the_choices() {
        let e = err(&one(
            "",
            r#"{"node":"n","read":{"type":"analog-input","address":1}}"#,
        ));
        assert!(
            e.contains("rtu `r`, node `n`: read type `analog-input` is not valid here"),
            "{e}"
        );
        assert!(
            e.contains("input-register, holding-register, discrete-input, coil"),
            "{e}"
        );
        let e = err(&one(
            "",
            r#"{"node":"n","read":{"type":"coil","address":1},"write":{"type":"input-register","address":1}}"#,
        ));
        assert!(
            e.contains("write type `input-register`") && e.contains("holding-register, coil"),
            "{e}"
        );
        let e = err(&one(
            r#""protocol":"dnp3","#,
            r#"{"node":"n","read":{"type":"coil","address":1}}"#,
        ));
        assert!(
            e.contains("read type `coil`") && e.contains("use analog-input"),
            "{e}"
        );
        let e = err(&one(
            r#""protocol":"dnp3","#,
            r#"{"node":"n","read":{"type":"analog-input","address":1},"write":{"type":"coil","address":1}}"#,
        ));
        assert!(
            e.contains("write type `coil`") && e.contains("use analog-output"),
            "{e}"
        );
    }

    #[test]
    fn modbus_accepts_every_read_and_write_type() {
        for t in [
            "input-register",
            "holding-register",
            "discrete-input",
            "coil",
        ] {
            let p = format!(r#"{{"node":"n","read":{{"type":"{t}","address":0}}}}"#);
            Config::parse(&one(r#""protocol":"modbus","#, &p)).unwrap();
        }
        for t in ["holding-register", "coil"] {
            let p = format!(
                r#"{{"node":"n","read":{{"type":"coil","address":0}},"write":{{"type":"{t}","address":0}}}}"#
            );
            Config::parse(&one("", &p)).unwrap();
        }
    }

    #[test]
    fn unknown_and_unused_keys_are_warnings() {
        let p = r#"{"node":"n","x":1,"read":{"type":"coil","address":1,"y":2},"write":{"type":"coil","address":1,"z":3}}"#;
        let json = format!(
            r#"{{"top":1,"rtus":[{{"name":"r","host":"h","rtu":1,"master":2,"outstation":3,"points":[{p}]}},
            {{"name":"d","host":"h","protocol":"dnp3","unit":2,"scale":[0,1],"points":[{{"node":"m","read":{{"type":"analog-input","address":1}}}}]}}]}}"#
        );
        let w = Config::parse(&json).unwrap().warnings;
        assert_eq!(
            w,
            [
                "unknown key `top`",
                "rtu `r`: unknown key `rtu`",
                "rtu `r`: `master` is not used by Modbus",
                "rtu `r`: `outstation` is not used by Modbus",
                "rtu `r`, node `n`: unknown key `x`",
                "rtu `r`, node `n`: read: unknown key `y`",
                "rtu `r`, node `n`: write: unknown key `z`",
                "rtu `d`: `unit` is not used by Dnp3",
                "rtu `d`: `scale` is not used by Dnp3",
            ]
        );
    }

    #[test]
    fn pump_station_fixture_parses() {
        let c = Config::parse(include_str!(
            "../../tests/fixtures/opc/pump-station-modbus.json"
        ))
        .unwrap();
        assert!(c.warnings.is_empty(), "{:?}", c.warnings);
        assert_eq!(
            (c.host.as_str(), c.port, c.rtus.len()),
            ("0.0.0.0", 4840, 2)
        );
        assert!(c
            .rtus
            .iter()
            .all(|r| r.protocol == Protocol::Modbus && r.unit == 1));
        assert_eq!(
            c.rtus.iter().map(|r| r.points.len()).collect::<Vec<_>>(),
            [15, 31]
        );
        assert_eq!(
            (c.rtus[0].scale, c.rtus[1].scale),
            ((0.0, 1000.0), (-600.0, 1800.0))
        );
        let p = &c.rtus[0].points[0];
        assert_eq!(p.node, "rtu-1.pump.active");
        assert_eq!(
            p.read,
            Access {
                kind: PointType::DiscreteInput,
                address: 10000
            }
        );
        assert_eq!(
            p.write,
            Some(Access {
                kind: PointType::Coil,
                address: 0
            })
        );
    }

    #[test]
    fn waterway_fixture_parses() {
        let c = Config::parse(include_str!("../../tests/fixtures/opc/waterway-dnp3.json")).unwrap();
        assert!(c.warnings.is_empty(), "{:?}", c.warnings);
        assert!(c
            .rtus
            .iter()
            .all(|r| r.protocol == Protocol::Dnp3
                && (r.master, r.outstation, r.port) == (1, 10, 20000)));
        assert_eq!(
            c.rtus.iter().map(|r| r.points.len()).collect::<Vec<_>>(),
            [10, 8]
        );
        let writes = c
            .rtus
            .iter()
            .flat_map(|r| &r.points)
            .filter_map(|p| p.write)
            .collect::<Vec<_>>();
        assert_eq!(writes.len(), 4);
        assert!(writes.iter().all(|w| w.kind == PointType::AnalogOutput));
    }
}
