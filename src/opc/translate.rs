//! `opc_gateway.json` to a field device configuration (spec sections 3, 6 and 7): one `fep` client for each RTU, one tag for each
//! read point, one for each write point and one status tag for each RTU, which the status node of the RTU also shows.
//! `Config::parse` of the XML must accept it under `--strict`.

use super::config::{status_node, Access, Config, Point, Protocol, Rtu};
use crate::gt::escape;
use std::fmt::Write;

/// The FD cycle: a write waits for the end of it, then goes down on the next (spec section 6).
pub const CYCLE_MS: u32 = 100;

/// The tags of one node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeTags {
    pub node: String,
    pub rtu: String,
    /// The tag that shows the value of the node: its read point.
    pub read: String,
    /// The tag that a client write goes to: `None` for a read-only node. It is `read` when both points name the same type and
    /// address, else a tag of its own.
    pub write: Option<String>,
    /// The read point is a coil or a discrete input: the value is 0 or 1.
    pub binary: bool,
}

/// Every tag of the gateway, as `translate` declares them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewayTags {
    pub nodes: Vec<NodeTags>,
    /// `(rtu, tag)`: the tag is true while the RTU session is up and the last poll was answered.
    pub status: Vec<(String, String)>,
}

pub fn gateway_tags(cfg: &Config) -> GatewayTags {
    let nodes = cfg
        .rtus
        .iter()
        .flat_map(|r| r.points.iter().map(move |p| node_tags(r, p)))
        .collect();
    let status = cfg
        .rtus
        .iter()
        .map(|r| (r.name.clone(), status_tag(r)))
        .collect();
    GatewayTags { nodes, status }
}

fn status_tag(r: &Rtu) -> String {
    format!("{}/status", r.name)
}

/// A read and a write point of one type and address are one tag.
fn shared(p: &Point) -> bool {
    p.write == Some(p.read)
}

fn split_tag(node: &str) -> String {
    format!("{node}/write")
}

/// The tag that a client write of the node of `p` goes to.
pub fn write_tag(p: &Point) -> Option<String> {
    p.write.map(|_| {
        if shared(p) {
            p.node.clone()
        } else {
            split_tag(&p.node)
        }
    })
}

fn node_tags(r: &Rtu, p: &Point) -> NodeTags {
    NodeTags {
        node: p.node.clone(),
        rtu: r.name.clone(),
        read: p.node.clone(),
        write: write_tag(p),
        binary: p.read.kind.binary(),
    }
}

/// The FD `config.xml` of the gateway, and warnings for the settings that it had to change.
pub fn translate(cfg: &Config) -> (String, Vec<String>) {
    let mut xml = format!(
        "<SCEPTRE>\n<field-device>\n<name>opc-gateway</name>\n<cycle-time>{CYCLE_MS}</cycle-time>\n<comms>\n"
    );
    let mut warnings = Vec::new();
    for r in &cfg.rtus {
        match r.protocol {
            Protocol::Modbus => modbus(&mut xml, r, cfg.poll_interval),
            Protocol::Dnp3 => dnp3(&mut xml, r, cfg.poll_interval, &mut warnings),
        }
    }
    opcua(&mut xml, cfg);
    xml.push_str("</comms>\n</field-device>\n</SCEPTRE>\n");
    (xml, warnings)
}

/// The OPC UA server, after the clients: they declare the tags that its nodes show. A write is rounded to a count of the RTU's
/// register range, so the node gets the range of its write point.
fn opcua(xml: &mut String, cfg: &Config) {
    let _ = writeln!(
        xml,
        "<opcua-server>\n<endpoint>tcp://{}:{}</endpoint>\n<namespace-uri>{}</namespace-uri>",
        escape(&cfg.host),
        cfg.port,
        escape(&cfg.namespace_uri)
    );
    for r in &cfg.rtus {
        for p in &r.points {
            let _ = write!(xml, "<node><tag>{}</tag>", escape(&p.node));
            if let (Some(t), Some(a)) = (write_tag(p), p.write) {
                let _ = write!(xml, "<write-tag>{}</write-tag>{}", escape(&t), range(a, r));
            }
            let _ = writeln!(
                xml,
                "<status-tag>{}</status-tag></node>",
                escape(&status_tag(r))
            );
        }
    }
    // the status node of each RTU: its status tag, 1 or 0, always Good (a client that ignores status codes still sees a loss)
    for r in &cfg.rtus {
        let _ = writeln!(
            xml,
            "<node><name>{}</name><tag>{}</tag></node>",
            escape(&status_node(&r.name)),
            escape(&status_tag(r))
        );
    }
    xml.push_str("</opcua-server>\n");
}

/// The keys of a connection that both protocols have.
fn connection(xml: &mut String, r: &Rtu) {
    let _ = writeln!(
        xml,
        "<endpoint>tcp://{}:{}</endpoint>",
        escape(&r.host),
        r.port
    );
    let _ = writeln!(xml, "<status-tag>{}</status-tag>", escape(&status_tag(r)));
}

/// The point elements: the read point, then the write point when it has its own tag.
fn points(xml: &mut String, r: &Rtu) {
    for p in &r.points {
        point(xml, p.read, &p.node, r);
        if let (Some(w), false) = (p.write, shared(p)) {
            point(xml, w, &split_tag(&p.node), r);
        }
    }
}

/// The register range of an analog Modbus point; empty for anything else.
fn range(a: Access, r: &Rtu) -> String {
    match r.protocol == Protocol::Modbus && !a.kind.binary() {
        true => format!(
            "<max-value>{}</max-value><min-value>{}</min-value>",
            r.scale.1, r.scale.0
        ),
        false => String::new(),
    }
}

fn point(xml: &mut String, a: Access, tag: &str, r: &Rtu) {
    let name = a.kind.name();
    let range = range(a, r);
    let _ = writeln!(
        xml,
        "<{name}><address>{}</address>{range}<tag>{}</tag></{name}>",
        a.address,
        escape(tag)
    );
}

fn modbus(xml: &mut String, r: &Rtu, poll: f64) {
    xml.push_str("<modbus-client>\n<mode>fep</mode>\n<modbus-connection>\n");
    connection(xml, r);
    let _ = writeln!(
        xml,
        "<unit-id>{}</unit-id>\n<scan-rate>{poll}</scan-rate>",
        r.unit
    );
    points(xml, r);
    xml.push_str("</modbus-connection>\n</modbus-client>\n");
}

/// The DNP3 master scans in whole seconds: a fraction rounds up, with a warning.
fn dnp3(xml: &mut String, r: &Rtu, poll: f64, warnings: &mut Vec<String>) {
    let secs = poll.ceil();
    if secs != poll {
        warnings.push(format!(
            "rtu `{}`: poll_interval {poll} is rounded up to {secs} s, because the DNP3 master scans in whole seconds",
            r.name
        ));
    }
    let _ = writeln!(
        xml,
        "<dnp3-client>\n<mode>fep</mode>\n<address>{}</address>\n<scan-rate>{secs}</scan-rate>\n<dnp3-connection>",
        r.master
    );
    connection(xml, r);
    let _ = writeln!(xml, "<address>{}</address>", r.outstation);
    points(xml, r);
    xml.push_str("</dnp3-connection>\n</dnp3-client>\n");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(rtu_keys: &str, points: &str) -> Config {
        let json = format!(
            r#"{{"poll_interval":0.5,"rtus":[{{"name":"r","host":"h",{rtu_keys}"points":[{points}]}}]}}"#
        );
        Config::parse(&json).unwrap()
    }

    const SAME: &str =
        r#"{"node":"a","read":{"type":"coil","address":1},"write":{"type":"coil","address":1}}"#;
    const SPLIT: &str = r#"{"node":"b","read":{"type":"input-register","address":30000},"write":{"type":"holding-register","address":40000}}"#;
    const RO: &str = r#"{"node":"c","read":{"type":"discrete-input","address":7}}"#;

    #[test]
    fn a_write_point_of_the_read_type_and_address_shares_its_tag() {
        let t = gateway_tags(&cfg("", &[SAME, SPLIT, RO].join(",")));
        let got: Vec<_> = t
            .nodes
            .iter()
            .map(|n| {
                (
                    n.node.as_str(),
                    n.read.as_str(),
                    n.write.as_deref(),
                    n.binary,
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                ("a", "a", Some("a"), true),
                ("b", "b", Some("b/write"), false),
                ("c", "c", None, true),
            ]
        );
        assert_eq!(t.status, [("r".to_string(), "r/status".to_string())]);
    }

    #[test]
    fn the_same_address_of_another_type_is_another_tag() {
        let p = r#"{"node":"a","read":{"type":"input-register","address":5},"write":{"type":"holding-register","address":5}}"#;
        assert_eq!(
            gateway_tags(&cfg("", p)).nodes[0].write.as_deref(),
            Some("a/write")
        );
        let p = r#"{"node":"a","read":{"type":"holding-register","address":5},"write":{"type":"holding-register","address":6}}"#;
        assert_eq!(
            gateway_tags(&cfg("", p)).nodes[0].write.as_deref(),
            Some("a/write")
        );
    }

    #[test]
    fn modbus_gets_unit_scan_rate_status_and_scaled_registers() {
        let (xml, warnings) = translate(&cfg(
            r#""unit":3,"scale":[-600,1800],"#,
            &[SAME, SPLIT, RO].join(","),
        ));
        assert!(warnings.is_empty());
        for want in [
            "<cycle-time>100</cycle-time>",
            "<mode>fep</mode>",
            "<endpoint>tcp://h:502</endpoint>",
            "<status-tag>r/status</status-tag>",
            "<unit-id>3</unit-id>",
            "<scan-rate>0.5</scan-rate>",
            "<coil><address>1</address><tag>a</tag></coil>",
            "<input-register><address>30000</address><max-value>1800</max-value><min-value>-600</min-value><tag>b</tag></input-register>",
            "<holding-register><address>40000</address><max-value>1800</max-value><min-value>-600</min-value><tag>b/write</tag></holding-register>",
            "<discrete-input><address>7</address><tag>c</tag></discrete-input>",
        ] {
            assert!(xml.contains(want), "{want}\n{xml}");
        }
        let clients = xml.split("<opcua-server>").next().unwrap();
        assert_eq!(clients.matches("<tag>a</tag>").count(), 1);
    }

    #[test]
    fn the_opcua_server_comes_last_with_a_node_for_each_point() {
        let (xml, _) = translate(&cfg(
            r#""scale":[-600,1800],"#,
            &[SAME, SPLIT, RO].join(","),
        ));
        let want = "<opcua-server>\n<endpoint>tcp://0.0.0.0:4840</endpoint>\n<namespace-uri>urn:waterway:opc</namespace-uri>\n\
            <node><tag>a</tag><write-tag>a</write-tag><status-tag>r/status</status-tag></node>\n\
            <node><tag>b</tag><write-tag>b/write</write-tag><max-value>1800</max-value><min-value>-600</min-value><status-tag>r/status</status-tag></node>\n\
            <node><tag>c</tag><status-tag>r/status</status-tag></node>\n\
            <node><name>r.status</name><tag>r/status</tag></node>\n\
            </opcua-server>\n</comms>";
        assert!(xml.contains(want), "{xml}");
        let json = r#"{"opc_endpoint":"opc.tcp://127.0.0.1:4841","namespace_uri":"urn:a&b","rtus":[{"name":"r","host":"h","protocol":"dnp3","points":[{"node":"a","read":{"type":"analog-input","address":2},"write":{"type":"analog-output","address":2}}]}]}"#;
        let (xml, _) = translate(&Config::parse(json).unwrap());
        assert!(xml.contains("<endpoint>tcp://127.0.0.1:4841</endpoint>\n<namespace-uri>urn:a&amp;b</namespace-uri>\n<node><tag>a</tag><write-tag>a/write</write-tag><status-tag>"), "{xml}");
    }

    #[test]
    fn dnp3_gets_its_link_addresses_and_whole_second_scans() {
        let p = r#"{"node":"a","read":{"type":"analog-input","address":2},"write":{"type":"analog-output","address":2}}"#;
        let (xml, warnings) = translate(&cfg(
            r#""protocol":"dnp3","master":4,"outstation":9,"port":2000,"#,
            p,
        ));
        for want in [
            "<dnp3-client>\n<mode>fep</mode>\n<address>4</address>\n<scan-rate>1</scan-rate>",
            "<endpoint>tcp://h:2000</endpoint>",
            "<address>9</address>",
            "<analog-input><address>2</address><tag>a</tag></analog-input>",
            "<analog-output><address>2</address><tag>a/write</tag></analog-output>",
        ] {
            assert!(xml.contains(want), "{want}\n{xml}");
        }
        assert!(!xml.contains("<unit-id>") && !xml.contains("max-value"));
        assert_eq!(warnings.len(), 1);
        assert!(
            warnings[0].contains("rtu `r`: poll_interval 0.5 is rounded up to 1 s"),
            "{warnings:?}"
        );
    }

    #[test]
    fn a_whole_second_poll_interval_is_not_a_warning() {
        let json = r#"{"poll_interval":2,"rtus":[{"name":"r","host":"h","protocol":"dnp3","points":[{"node":"a","read":{"type":"analog-input","address":2}}]}]}"#;
        let (xml, warnings) = translate(&Config::parse(json).unwrap());
        assert!(warnings.is_empty());
        assert!(xml.contains("<scan-rate>2</scan-rate>"));
    }

    #[test]
    fn markup_characters_in_names_are_escaped() {
        let p = r#"{"node":"a<b&c","read":{"type":"coil","address":1}}"#;
        let (xml, _) = translate(&cfg("", p));
        assert!(xml.contains("<tag>a&lt;b&amp;c</tag>"), "{xml}");
        roxmltree::Document::parse(&xml).unwrap();
    }
}
