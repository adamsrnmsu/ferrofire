use crate::common::ports;
use ferrofire::pull::tags_from_file;
use ferrofire::studio::range::{
    diff, health, load, load_posted, load_text, Health, Query, RNode, Range, Reach, Route, Tag,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Duration;

const SOAP: &str = "tests/fixtures/range/soap";
const WATERWAY: &str = "tests/fixtures/range/waterway";

fn none() -> BTreeMap<String, String> {
    BTreeMap::new()
}

fn node<'a>(r: &'a Range, h: &str) -> &'a RNode {
    r.nodes.iter().find(|n| n.host == h).unwrap()
}

fn tmp(t: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("ff-range-{}-{t}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn soap_ingest_nodes_roles_ips() {
    let r = load(Path::new(SOAP));
    assert_eq!(r.name, "soap");
    assert_eq!(r.nodes.len(), 9);
    let roles = |role: &str| r.nodes.iter().filter(|n| n.role == role).count();
    assert_eq!(
        (roles("provider"), roles("fd-server"), roles("plain")),
        (1, 4, 4)
    );
    let p = node(&r, "power-provider");
    assert_eq!(p.endpoints.rep.as_deref(), Some("tcp://172.16.1.2:5555"));
    let rtu = node(&r, "rtu-1");
    assert_eq!(rtu.provider.as_deref(), Some("power-provider"));
    assert_eq!(rtu.endpoints.rep.as_deref(), Some("tcp://172.16.1.2:5555"));
    assert_eq!(
        rtu.endpoints.publish.as_deref(),
        Some("udp://172.16.1.4;239.0.0.1:40000")
    );
    assert_eq!(
        rtu.endpoints.control.as_deref(),
        Some("tcp://172.16.1.4:1340")
    );
    assert_eq!(
        rtu.endpoints.protocols,
        [("dnp3".to_string(), "tcp://10.117.4.101:20000".to_string())]
    );
    assert_eq!(rtu.ifaces.len(), 2);
    assert_eq!(rtu.os, "linux");
    let edges: Vec<_> = r
        .edges
        .iter()
        .map(|e| (e.from.as_str(), e.to.as_str(), e.kind))
        .collect();
    assert_eq!(edges.len(), 4);
    assert!(edges.contains(&("rtu-3", "power-provider", "provider")));
    assert!(
        r.issues.iter().all(|i| i.severity != "error"),
        "{:?}",
        r.issues
    );
}

/// The soap scenario names bus-alert as a SCEPTRE `type: alert` device; ingest reads hosts, not element types, and says nothing.
#[test]
fn a_scenario_with_an_alert_device_ingests_clean() {
    let sc = std::fs::read_to_string(format!("{SOAP}/scenario.yaml")).unwrap();
    assert!(sc.contains("name: bus-alert\n                type: alert"));
    assert!(load(Path::new(SOAP)).issues.is_empty());
}

#[test]
fn rtu1_tags_equal_pull_tags_from_file() {
    let r = load(Path::new(SOAP));
    let c = node(&r, "rtu-1").config.as_ref().unwrap();
    assert_eq!(c.path, "injects/override/rtu-1_config.xml");
    let want: BTreeSet<String> = tags_from_file(&format!("{SOAP}/{}", c.path))
        .unwrap()
        .into_iter()
        .collect();
    assert_eq!(c.tags.iter().cloned().collect::<BTreeSet<_>>(), want);
    assert_eq!(c.tags.len(), want.len());
    assert_eq!(c.outputs.len(), 2);
    assert_eq!(c.output_endpoint.as_deref(), Some("tcp://172.16.1.2:5555"));
    assert_eq!(
        c.comms,
        [(
            "dnp3-server".to_string(),
            "tcp://10.117.4.101:20000".to_string()
        )]
    );
    assert!(node(&r, "ignition").config.is_none());
}

const SC: &str = "apiVersion: phenix.sandia.gov/v2\nkind: Scenario\nmetadata: {name: s, annotations: {topology: tp-real}}\nspec:\n  apps:\n  - name: sceptre\n    hosts:\n    - hostname: prov\n      metadata: {type: provider, simulator: Quantum}\n    - hostname: rtu\n      metadata: {type: fd-server, provider: prov, modbus: [{name: pump, type: pump}]}\n    - hostname: hmi1\n      metadata: {type: hmi, connected_scadas: [nobody, rtu]}\n    - hostname: hist\n      metadata: {type: historian, primary: hmi1}\n    - hostname: ghost\n      metadata: {type: fd-client}\n";
const TP: &str = "apiVersion: phenix.sandia.gov/v1\nkind: Topology\nmetadata: {name: tp-real}\nspec:\n  nodes:\n  - general: {hostname: prov}\n    network: {interfaces: [{name: mgmt, vlan: MGMT, address: 10.0.0.2}]}\n  - general: {hostname: rtu}\n    hardware: {os_type: linux}\n    network: {interfaces: [{name: s0, type: serial, vlan: S, address: 9.9.9.9}, {name: IF0, vlan: ICS, address: 10.1.1.5}, {name: m, vlan: Mgmt, address: 10.0.0.5}]}\n  - general: {hostname: hmi1}\n    network: {interfaces: [{name: x, vlan: ICS, address: 10.1.1.5}]}\n  - general: {hostname: hist}\n  - general: {hostname: router}\n  - general: {hostname: \"evil/../x\"}\n";

#[test]
fn topology_found_by_annotation_when_names_differ() {
    let d = tmp("ann");
    std::fs::write(d.join("a-scenario.yaml"), SC).unwrap();
    std::fs::write(
        d.join("b-decoy.yaml"),
        TP.replace("tp-real", "decoy").replace("hist", "histx"),
    )
    .unwrap();
    std::fs::write(d.join("c-topology.yaml"), TP).unwrap();
    std::fs::write(
        d.join("range.yaml"),
        "control: {rtu: 'tcp://127.0.0.1:2000'}\nreach: {rtu: '127.0.0.1:2001'}\n",
    )
    .unwrap();
    let r = load(&d);
    assert_eq!(r.name, "tp-real");
    assert_eq!(
        node(&r, "rtu").endpoints.control.as_deref(),
        Some("tcp://127.0.0.1:2000")
    );
    assert_eq!(r.reach.reach["rtu"], "127.0.0.1:2001");
    std::fs::remove_dir_all(&d).ok();
}

fn posted_errors(reach: &str, tp: &str, allow: bool) -> Vec<String> {
    let reach = serde_saphyr::from_str(reach).unwrap();
    let r = load_posted(SC, tp, &none(), &reach, allow);
    let mut e: Vec<_> = (r.issues.iter())
        .filter(|i| i.severity == "error")
        .map(|i| i.msg.clone())
        .collect();
    e.extend(r.reach.reach.keys().map(|k| format!("kept {k}")));
    e
}

#[test]
fn a_posted_range_may_not_name_loopback_link_local_unspecified_or_multicast() {
    for (ip, class) in [
        ("127.0.0.1", "loopback"),
        ("[::1]", "loopback"),
        ("[::ffff:127.0.0.1]", "loopback"),
        ("169.254.169.254", "link-local"),
        ("[fe80::1]", "link-local"),
        ("0.0.0.0", "unspecified"),
        ("224.0.0.1", "multicast"),
    ] {
        let e = posted_errors(&format!("reach: {{rtu: '{ip}:80'}}"), TP, false);
        assert!(e.len() == 1 && e[0].contains(class), "{ip}: {e:?}");
        let tp = TP.replace(
            "address: 10.1.1.5}, {name: m",
            &format!("address: {}}}, {{name: m", ip.trim_matches(['[', ']'])),
        );
        let e = posted_errors("{}", &tp, false);
        assert!(e.iter().any(|m| m.contains(class)), "{ip}: {e:?}");
    }
    assert_eq!(
        posted_errors("reach: {rtu: '10.1.1.5:80'}", TP, false),
        ["kept rtu"]
    );
}

#[test]
fn loopback_in_a_posted_range_needs_the_opt_in_and_the_other_classes_stay_refused() {
    assert_eq!(
        posted_errors("reach: {rtu: '127.0.0.1:80'}", TP, true),
        ["kept rtu"]
    );
    assert_eq!(
        posted_errors("reach: {rtu: '[::1]:80'}", TP, true),
        ["kept rtu"]
    );
    assert_eq!(
        posted_errors("reach: {rtu: '0.0.0.0:80'}", TP, true).len(),
        1
    );
}

#[test]
fn a_cidr_interface_address_is_an_error_real_topologies_write_the_mask_apart() {
    let tp = TP.replace(
        "address: 10.1.1.5}, {name: m",
        "address: 10.1.1.5/24}, {name: m",
    );
    let e = posted_errors("{}", &tp, false);
    assert!(
        e.iter()
            .any(|m| m.contains("10.1.1.5/24") && m.contains("not an IP address")),
        "{e:?}"
    );
}

#[test]
fn load_reports_missing_pieces_as_issues() {
    let gone = load(Path::new("tests/fixtures/range/nope"));
    assert!(gone.nodes.is_empty() && gone.issues[0].severity == "error");
    let d = tmp("miss");
    assert!(load(&d).issues[0].msg.contains("no Scenario"));
    std::fs::write(d.join("s.yaml"), SC).unwrap();
    assert!(load(&d).issues[0].msg.contains("no Topology"));
    std::fs::write(
        d.join("t.yaml"),
        "kind: Topology\nmetadata: {name: other}\nspec: {nodes: []}\n",
    )
    .unwrap();
    assert_eq!(load(&d).name, "other");
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn host_without_sceptre_entry_is_plain() {
    let r = load_text(SC, TP, &none(), &Reach::default());
    assert_eq!(node(&r, "router").role, "plain");
    assert!(node(&r, "router").endpoints.rep.is_none());
}

#[test]
fn unknown_simulator_is_accepted_as_string() {
    let r = load_text(SC, TP, &none(), &Reach::default());
    assert_eq!(node(&r, "prov").role, "provider");
    assert!(r
        .issues
        .iter()
        .any(|i| i.msg.contains("unknown simulator `Quantum`") && i.severity == "info"));
    assert_eq!(
        node(&r, "prov").endpoints.rep.as_deref(),
        Some("tcp://10.0.0.2:5555")
    );
}

#[test]
fn an_interface_address_that_is_not_an_ip_is_refused_at_ingest() {
    for bad in ["evil.example", "10.0.0.2:80/x", "10.0.0.2/24"] {
        let tp = TP.replace("address: 10.0.0.2}", &format!("address: \"{bad}\"}}"));
        let r = load_text(SC, &tp, &none(), &Reach::default());
        assert!(
            r.issues.iter().any(|i| i.severity == "error"
                && i.host.as_deref() == Some("prov")
                && i.msg.contains(bad)),
            "{bad}: {:?}",
            r.issues
        );
        assert_eq!(node(&r, "prov").endpoints.rep, None, "{bad}");
        assert!(node(&r, "prov").ifaces.iter().all(|i| i.address.is_empty()));
    }
    let ok = load_text(SC, TP, &none(), &Reach::default());
    assert!(!ok.issues.iter().any(|i| i.msg.contains("not an IP")));
}

#[test]
fn a_reach_value_that_is_not_an_ip_and_port_is_refused_at_ingest() {
    let mut reach = Reach::default();
    reach
        .control
        .insert("rtu".into(), "tcp://evil.example:1340".into());
    reach
        .control
        .insert("prov".into(), "tcp://10.9.9.9:1340".into());
    reach
        .reach
        .insert("prov".into(), "evil.example:5555".into());
    reach.reach.insert("rtu".into(), "127.0.0.1:2222".into());
    let r = load_text(SC, TP, &none(), &reach);
    let errs: Vec<_> = r
        .issues
        .iter()
        .filter(|i| i.severity == "error")
        .map(|i| i.msg.as_str())
        .collect();
    assert_eq!(errs.len(), 2, "{errs:?}");
    assert!(errs.iter().any(|m| m.contains("evil.example:5555")));
    assert!(errs.iter().any(|m| m.contains("tcp://evil.example:1340")));
    assert!(r.has_error(&[]));
    assert_eq!(r.reach.control.len(), 1);
    assert_eq!(r.reach.reach.len(), 1);
    assert_eq!(r.reach.reach["rtu"], "127.0.0.1:2222");
}

#[test]
fn edges_dangling_duplicates_and_roles() {
    let r = load_text(SC, TP, &none(), &Reach::default());
    let e: Vec<_> = r
        .edges
        .iter()
        .map(|e| (e.from.as_str(), e.to.as_str(), e.kind))
        .collect();
    assert!(e.contains(&("rtu", "prov", "provider")));
    assert!(e.contains(&("hmi1", "rtu", "connected")));
    assert!(e.contains(&("hist", "hmi1", "connected")));
    assert!(!e.iter().any(|x| x.1 == "nobody"));
    let msgs: Vec<_> = r.issues.iter().map(|i| i.msg.as_str()).collect();
    assert!(msgs
        .iter()
        .any(|m| m.contains("connected_scadas `nobody` is not a host")));
    assert!(msgs.iter().any(|m| m.contains("10.1.1.5 is also on")));
    assert!(r
        .issues
        .iter()
        .any(|i| i.host.as_deref() == Some("ghost") && i.msg.contains("not in the topology")));
    // the serial interface is not where protocols are served; the mgmt vlan match ignores case
    let rtu = node(&r, "rtu");
    assert_eq!(
        rtu.endpoints.protocols,
        [("modbus".to_string(), "tcp://10.1.1.5:502".to_string())]
    );
    assert_eq!(
        rtu.endpoints.control.as_deref(),
        Some("tcp://10.0.0.5:1340")
    );
    assert_eq!(
        rtu.endpoints.publish.as_deref(),
        Some("udp://10.0.0.5;239.0.0.1:40000")
    );
}

#[test]
fn bad_documents_are_issues_not_errors() {
    let bad = load_text("kind: [", TP, &none(), &Reach::default());
    assert!(bad.nodes.is_empty() && bad.issues[0].msg.starts_with("scenario:"));
    let kinds = load_text(TP, SC, &none(), &Reach::default());
    assert!(kinds
        .issues
        .iter()
        .any(|i| i.msg.contains("scenario file has kind `Topology`")));
    assert!(kinds
        .issues
        .iter()
        .any(|i| i.msg.contains("topology file has kind `Scenario`")));
    let both = load_text("[", "[", &none(), &Reach::default());
    assert_eq!(both.issues.len(), 2);
    let wrong = load_text(
        &SC.replace("tp-real", "tp-other"),
        TP,
        &none(),
        &Reach::default(),
    );
    assert!(wrong
        .issues
        .iter()
        .any(|i| i.msg.contains("wants topology `tp-other`")));
}

#[test]
fn bad_config_xml_is_an_issue_not_an_error() {
    let mut c = none();
    c.insert("rtu".into(), "<SCEPTRE><field-device>".into());
    c.insert("prov".into(), "<SCEPTRE/>".into());
    let r = load_text(SC, TP, &c, &Reach::default());
    assert_eq!(r.nodes.len(), 5);
    assert!(node(&r, "rtu").config.is_none());
    let errs: Vec<_> = r.issues.iter().filter(|i| i.severity == "error").collect();
    assert_eq!(errs.len(), 2);
    assert!(errs.iter().any(|i| i.msg.contains("no <field-device>")));
}

#[test]
fn host_name_charset_and_2mib_cap() {
    let r = load_text(SC, TP, &none(), &Reach::default());
    assert!(r.nodes.iter().all(|n| !n.host.contains('/')));
    assert!(r.issues.iter().any(|i| i.msg.contains("evil/../x")));
    let big = "x".repeat(2 * 1024 * 1024 + 1);
    assert!(load_text(&big, TP, &none(), &Reach::default()).issues[0]
        .msg
        .contains("2 MiB"));
    let mut c = none();
    c.insert("rtu".into(), big.clone());
    let r = load_text(SC, TP, &c, &Reach::default());
    assert!(r
        .issues
        .iter()
        .any(|i| i.host.as_deref() == Some("rtu") && i.msg.contains("2 MiB")));
    // exactly 2 MiB is read, and fails for another reason
    let edge = "x".repeat(2 * 1024 * 1024);
    assert!(!load_text(&edge, TP, &none(), &Reach::default()).issues[0]
        .msg
        .contains("2 MiB"));
    c.insert("rtu".into(), edge);
    let r = load_text(SC, TP, &c, &Reach::default());
    assert!(r
        .issues
        .iter()
        .any(|i| i.host.as_deref() == Some("rtu") && !i.msg.contains("2 MiB")));
    // load() skips an over-size file and builds no path from a bad host name
    let d = tmp("cap");
    std::fs::write(d.join("s.yaml"), SC).unwrap();
    std::fs::write(d.join("t.yaml"), TP).unwrap();
    std::fs::write(d.join("big.yaml"), &big).unwrap();
    std::fs::create_dir_all(d.join("rtu")).unwrap();
    std::fs::write(d.join("rtu/config.xml"), &big).unwrap();
    let r = load(&d);
    assert_eq!(r.nodes.len(), 5);
    assert!(node(&r, "rtu").config.is_none());
    std::fs::remove_dir_all(&d).ok();
}

fn q(tags: &[&str]) -> Query {
    Query {
        tags: tags.iter().map(|s| s.to_string()).collect(),
    }
}

fn t(host: &str, name: &str) -> Tag {
    Tag {
        host: host.into(),
        name: name.into(),
    }
}

#[test]
fn diff_one_case_per_drift_kind() {
    // QUERY lists names only, so the diff cannot know which tags are writable: no read_only_output, no unowned_output_tag
    let tags = [
        t("a", "ok.in"),
        t("a", "gone"),
        t("a", "ok.out"),
        t("b", "free"),
    ];
    let items = diff(&tags, &q(&["ok.in", "ok.out", "free", "extra"]));
    let got: Vec<_> = items
        .iter()
        .map(|i| (i.kind, i.severity, i.host.as_str(), i.tag.as_str()))
        .collect();
    assert_eq!(
        got,
        [
            ("missing_on_provider", "error", "a", "gone"),
            ("provider_unmapped", "info", "", "extra"),
        ]
    );
    assert_eq!(items[0].expected, "served by the provider");
    assert_eq!(items[0].actual, "absent");
}

#[test]
fn endpoint_drift_is_warned_per_device() {
    let r = load(Path::new(SOAP));
    assert!(r.endpoint_diff().is_empty());
    let xml = std::fs::read_to_string(format!("{SOAP}/injects/override/rtu-1_config.xml"))
        .unwrap()
        .replace("tcp://172.16.1.2:5555", "tcp://1.1.1.1:5555")
        .replace("udp://172.16.1.4;", "udp://9.9.9.9;");
    let mut c = none();
    c.insert("rtu-1".into(), xml);
    let sc = std::fs::read_to_string(format!("{SOAP}/scenario.yaml")).unwrap();
    let tp = std::fs::read_to_string(format!("{SOAP}/topology.yaml")).unwrap();
    let r = load_text(&sc, &tp, &c, &Reach::default());
    let items = r.endpoint_diff();
    let got: Vec<_> = items
        .iter()
        .map(|i| (i.kind, i.severity, i.expected.as_str(), i.actual.as_str()))
        .collect();
    assert_eq!(
        got,
        [
            (
                "output_endpoint",
                "warn",
                "tcp://172.16.1.2:5555",
                "tcp://1.1.1.1:5555"
            ),
            (
                "input_endpoint",
                "warn",
                "udp://172.16.1.4;239.0.0.1:40000",
                "udp://9.9.9.9;239.0.0.1:40000"
            ),
        ]
    );
    assert!(!r.has_error(&items));
}

#[test]
fn soap_files_diff_against_provider_tags() {
    let r = load(Path::new(SOAP));
    let all: BTreeSet<String> = r.config_tags().into_iter().map(|t| t.name).collect();
    let mut served = all.clone();
    served.remove("bus-alert.active");
    let items = r.sync(&Query { tags: served });
    let missing: Vec<_> = items
        .iter()
        .filter(|i| i.kind == "missing_on_provider")
        .collect();
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].tag, "bus-alert.active");
    assert!(r.has_error(&items));
    let items = r.sync(&Query { tags: all });
    // the provider serves far more tags than the four RTUs map: those are info, never an error
    assert!(items.iter().all(|i| i.kind == "provider_unmapped"));
    assert!(!r.has_error(&items));
}

#[test]
fn health_table() {
    let s = Duration::from_secs;
    assert_eq!(health(None), Health::Unreachable);
    assert_eq!(health(Some(Duration::from_millis(1999))), Health::Ok);
    assert_eq!(health(Some(s(2))), Health::Slow);
    assert_eq!(health(Some(s(5))), Health::Slow);
    assert_eq!(health(Some(Duration::from_millis(5001))), Health::Down);
    assert_eq!(
        serde_json::to_string(&Health::Unreachable).unwrap(),
        "\"unreachable\""
    );
    assert_eq!(
        serde_json::to_string(&Health::NotPolled).unwrap(),
        "\"not_polled\""
    );
}

#[test]
fn waterway_and_ffarm64_ingest() {
    let w = load(Path::new("tests/fixtures/range/waterway"));
    assert_eq!(w.name, "waterway-arm64");
    assert_eq!(w.nodes.iter().filter(|n| n.role == "fd-server").count(), 2);
    assert!(w
        .nodes
        .iter()
        .any(|n| n.role == "provider" && n.endpoints.rep.is_some()));
    assert!(
        w.issues.iter().all(|i| i.severity != "error"),
        "{:?}",
        w.issues
    );
    let f = load(Path::new("tests/fixtures/range/ffarm64"));
    assert_eq!(f.nodes.len(), 4);
    assert_eq!(
        node(&f, "rtu-2").endpoints.protocols[0].1,
        "tcp://10.1.1.102:20000"
    );
    assert!(f.issues.is_empty(), "{:?}", f.issues);
    assert_eq!(node(&f, "probe").role, "plain");
}

#[test]
fn the_provider_model_of_the_directory_is_read() {
    assert!(load(Path::new("tests/fixtures/range/ffarm64"))
        .deps
        .is_some());
    // no `model:` for the provider: nothing to read, nothing to say
    assert!(load(Path::new(SOAP)).deps.is_none());

    let d = tmp("badmodel");
    let ff = Path::new("tests/fixtures/range/ffarm64");
    for f in ["ffarm64-scenario.yaml", "ffarm64-topology.yaml"] {
        std::fs::copy(ff.join(f), d.join(f)).unwrap();
    }
    std::fs::create_dir(d.join("injects")).unwrap();
    std::fs::write(d.join("injects/model.yaml"), "version: 9").unwrap();
    let r = load(&d);
    assert!(r.deps.is_none());
    let i = r.issues.iter().find(|i| i.msg.contains("by time only"));
    assert_eq!(i.map(|i| i.severity), Some("info"), "{:?}", r.issues);

    // device logic writes provider tags that the model knows nothing of: the scenario `logic`, or the config itself
    let model = "injects/model.yaml";
    std::fs::copy(ff.join(model), d.join(model)).unwrap();
    assert!(load(&d).deps.is_some());
    let by_time_for = |host: &str| {
        let r = load(&d);
        assert!(r.deps.is_none());
        let i = r.issues.iter().find(|i| i.msg.contains("control logic"));
        assert_eq!(
            i.and_then(|i| i.host.as_deref()),
            Some(host),
            "{:?}",
            r.issues
        );
    };
    std::fs::create_dir(d.join("rtu-2")).unwrap();
    for element in [
        "<logic>a = 1</logic>",
        "<ladder><file>p.json</file></ladder>",
    ] {
        let xml = format!("<SCEPTRE><field-device>{element}</field-device></SCEPTRE>");
        std::fs::write(d.join("rtu-2/config.xml"), xml).unwrap();
        by_time_for("rtu-2");
    }
    std::fs::remove_dir_all(d.join("rtu-2")).unwrap();
    let sc = d.join("ffarm64-scenario.yaml");
    let text = std::fs::read_to_string(&sc).unwrap();
    let with = text.replacen(
        "type: fd-server",
        "type: fd-server\n        logic: a = 1",
        1,
    );
    assert_ne!(with, text);
    std::fs::write(&sc, with).unwrap();
    by_time_for("rtu-1");
    std::fs::remove_dir_all(&d).ok();
}

// ---- the OPC UA gateway ------------------------------------------------------------------------------------------

const E2E: &str = "tests/fixtures/range/e2e";

fn e2e(f: &str) -> String {
    std::fs::read_to_string(format!("{E2E}/{f}")).unwrap()
}

fn host_issues(r: &Range, h: &str) -> Vec<String> {
    (r.issues.iter())
        .filter(|i| i.host.as_deref() == Some(h))
        .map(|i| format!("{}: {}", i.severity, i.msg))
        .collect()
}

#[test]
fn a_node_that_injects_opc_gateway_json_is_a_gateway_with_its_tags_ports_and_rtu_edge() {
    let r = load(Path::new(E2E));
    let g = node(&r, "opc");
    assert_eq!(g.role, "opc-gateway");
    let c = g.config.as_ref().unwrap();
    assert_eq!(c.path, "injects/opc_gateway.json");
    assert_eq!(
        c.tags,
        [
            "e2e-fd.motor",
            "e2e-fd.level",
            "e2e-fd.start",
            "e2e-fd/status"
        ]
    );
    assert_eq!(c.outputs, ["e2e-fd.start"]);
    let e = &g.endpoints;
    assert_eq!(e.control.as_deref(), Some("tcp://127.0.0.6:1340"));
    assert_eq!(
        e.protocols,
        [("opcua".to_string(), "tcp://127.0.0.5:4840".to_string())]
    );
    // no provider: Studio never asks one about the gateway's tags
    assert_eq!((e.rep.as_deref(), e.publish.as_deref()), (None, None));
    let edges: Vec<_> = (r.edges.iter())
        .filter(|e| e.from == "opc")
        .map(|e| (e.to.as_str(), e.kind))
        .collect();
    assert_eq!(edges, [("e2e-fd", "connected")]);
    assert!(r.issues.is_empty(), "{:?}", r.issues);
    let q = q(&["motor", "tank.level", "start"]);
    let items = r.sync(&q);
    assert!(items.iter().all(|i| i.host != "opc"), "{items:?}");
    assert!(r.config_tags().iter().any(|t| t.host == "opc"));
}

#[test]
fn a_gateway_file_of_its_own_wins_and_range_yaml_names_its_control_port() {
    let d = tmp("gw-own");
    for f in ["scenario.yaml", "topology.yaml"] {
        std::fs::write(d.join(f), e2e(f)).unwrap();
    }
    std::fs::create_dir_all(d.join("opc")).unwrap();
    std::fs::create_dir_all(d.join("injects")).unwrap();
    let own = e2e("injects/opc_gateway.json").replace("4840", "4841");
    std::fs::write(d.join("opc/opc_gateway.json"), own).unwrap();
    std::fs::write(d.join("injects/opc_gateway.json"), "{").unwrap();
    std::fs::write(
        d.join("range.yaml"),
        "control: {opc: 'tcp://127.0.0.9:2000'}",
    )
    .unwrap();
    let r = load(&d);
    let g = node(&r, "opc");
    assert_eq!(g.config.as_ref().unwrap().path, "opc/opc_gateway.json");
    assert_eq!(g.endpoints.protocols[0].1, "tcp://127.0.0.5:4841");
    assert_eq!(g.endpoints.control.as_deref(), Some("tcp://127.0.0.9:2000"));
    // the injected file, by the name of its src
    std::fs::remove_file(d.join("opc/opc_gateway.json")).unwrap();
    let r = load(&d);
    assert!(node(&r, "opc").config.is_none());
    assert!(host_issues(&r, "opc")[0].starts_with("error: opc_gateway.json: "));
    // a src with no file name points at no file: the gateway has no tags and no OPC UA port, and says so
    let tp = e2e("topology.yaml").replace(
        "src: /phenix/topologies/e2e/injects/opc_gateway.json",
        "src: /",
    );
    std::fs::write(d.join("topology.yaml"), tp).unwrap();
    let r = load(&d);
    let g = node(&r, "opc");
    assert_eq!(g.role, "opc-gateway");
    assert!(g.config.is_none() && g.endpoints.protocols.is_empty());
    assert_eq!(g.endpoints.control.as_deref(), Some("tcp://127.0.0.9:2000"));
    assert_eq!(
        host_issues(&r, "opc"),
        ["warn: no opc_gateway.json: its tags and OPC UA port are unknown"]
    );
    assert!(!r.has_error(&[]));
    std::fs::remove_dir_all(&d).ok();
}

fn posted_gateway(json: &str, allow: bool) -> Range {
    let c = BTreeMap::from([("opc".to_string(), json.to_string())]);
    load_posted(
        &e2e("scenario.yaml"),
        &e2e("topology.yaml"),
        &c,
        &Reach::default(),
        allow,
    )
}

#[test]
fn a_posted_gateway_file_comes_in_configs_and_its_loopback_ports_need_the_opt_in() {
    let r = posted_gateway(&e2e("injects/opc_gateway.json"), true);
    let g = node(&r, "opc");
    assert_eq!(g.config.as_ref().unwrap().path, "opc/opc_gateway.json");
    assert_eq!(g.endpoints.protocols[0].1, "tcp://127.0.0.5:4840");
    assert_eq!(g.endpoints.control.as_deref(), Some("tcp://127.0.0.6:1340"));
    let r = posted_gateway(&e2e("injects/opc_gateway.json"), false);
    let g = node(&r, "opc");
    assert!(g.endpoints.protocols.is_empty() && g.endpoints.control.is_none());
    let e: Vec<_> = (host_issues(&r, "opc").into_iter())
        .filter(|m| m.starts_with("error"))
        .collect();
    assert!(
        e.len() == 2 && e.iter().all(|m| m.contains("loopback")),
        "{e:?}"
    );
}

#[test]
fn bad_gateway_files_are_issues_and_rtus_match_by_address_or_host_name() {
    for (json, want) in [
        ("{", "error: opc_gateway.json: EOF"),
        (r#"{"rtus":[]}"#, "error: opc_gateway.json: rtus is empty"),
    ] {
        let r = posted_gateway(json, true);
        assert!(node(&r, "opc").config.is_none());
        let got = host_issues(&r, "opc");
        assert!(got.len() == 1 && got[0].starts_with(want), "{got:?}");
    }
    let big = format!("{{\"x\":\"{}\"}}", "a".repeat(3 << 20));
    assert_eq!(
        host_issues(&posted_gateway(&big, true), "opc"),
        ["error: opc_gateway.json: file is over 2 MiB"]
    );
    // exactly 2 MiB is still read: trailing spaces after the JSON value are allowed
    let json = e2e("injects/opc_gateway.json");
    let edge = format!("{json}{}", " ".repeat((2 << 20) - json.len()));
    let r = posted_gateway(&edge, true);
    assert!(node(&r, "opc").config.is_some(), "{:?}", r.issues);
    let rtu = |name: &str, host: &str| {
        format!(
            r#"{{"name":"{name}","host":"{host}","points":[{{"node":"{name}.x","read":{{"type":"coil","address":1}}}}]}}"#
        )
    };
    let json = format!(
        r#"{{"rtus":[{},{},{}]}}"#,
        rtu("a", "e2e-dead"),
        rtu("b", "127.0.0.2"),
        rtu("c", "10.9.9.9")
    );
    let r = posted_gateway(&json, true);
    let to: Vec<_> = (r.edges.iter())
        .filter(|e| e.from == "opc")
        .map(|e| e.to.as_str())
        .collect();
    assert_eq!(to, ["e2e-dead", "e2e-provider"]);
    assert_eq!(
        host_issues(&r, "opc"),
        ["warn: opc_gateway.json: rtu host `10.9.9.9` is not in the topology"]
    );
}

/// The routes of the e2e range with these gateway RTUs, and these comms in the config of its RTU.
fn routes(rtus: &str, comms: &str) -> Vec<Route> {
    let xml = e2e("injects/override/e2e-fd_config.xml");
    let (head, rest) = xml.split_once("<comms>").unwrap();
    let tail = rest.split_once("</comms>").unwrap().1;
    let c = BTreeMap::from([
        ("opc".to_string(), format!(r#"{{"rtus":[{rtus}]}}"#)),
        (
            "e2e-fd".to_string(),
            format!("{head}<comms>{comms}</comms>{tail}"),
        ),
    ]);
    let (sc, tp) = (e2e("scenario.yaml"), e2e("topology.yaml"));
    let r = load_posted(&sc, &tp, &c, &Reach::default(), true);
    assert!(!r.has_error(&[]), "{:?}", r.issues);
    r.routes
}

#[test]
fn a_route_joins_a_write_of_the_gateway_to_the_tag_of_the_rtu() {
    let route = |tag: &str, via, point: &str, scale| Route {
        gateway: "opc".into(),
        tag: tag.into(),
        rtu: "e2e-fd".into(),
        via,
        point: point.into(),
        scale,
    };
    // the files of the fixture: a coil that is read and written; the points that are only read have none
    let coil = route("e2e-fd.start", "modbus", "var_start", None);
    assert_eq!(load(Path::new(E2E)).routes, [coil]);

    // registers: the scale of the gateway beside the range of the RTU, which has a default
    let reg = |a: u16, tag: &str, limits: &str| {
        format!(
            "<holding-register><address>{a}</address>{limits}<tag>{tag}</tag></holding-register>"
        )
    };
    let server = |port: u16| {
        let regs = [
            reg(1, "a", "<min-value>-5</min-value><max-value>5</max-value>"),
            reg(2, "b", "<max-value>5</max-value>"),
            reg(
                3,
                "flat",
                "<min-value>5</min-value><max-value>5</max-value>",
            ),
            reg(4, "not-written", ""),
        ];
        let at = format!("<endpoint>tcp://127.0.0.3:{port}</endpoint>");
        format!("<modbus-server>{at}{}</modbus-server>", regs.concat())
    };
    let w = |node: &str, a: u16| {
        format!(
            r#"{{"node":"{node}","read":{{"type":"input-register","address":9}},"write":{{"type":"holding-register","address":{a}}}}}"#
        )
    };
    // the host by its name, and by its address
    for host in ["e2e-fd", "127.0.0.3"] {
        let points = [w("n1", 1), w("n2", 2), w("n3", 3), w("n5", 5)].join(",");
        let rtu = format!(
            r#"{{"name":"r","host":"{host}","port":5020,"scale":[0,10],"points":[{points}]}}"#
        );
        // a second server on another port is another device to the gateway
        let two = server(5020) + &server(5021);
        let want = [
            ("n1/write", "a", [(0.0, 10.0), (-5.0, 5.0)]),
            ("n2/write", "b", [(0.0, 10.0), (-1000.0, 2000.0)]),
        ];
        assert_eq!(
            routes(&rtu, &two),
            want.map(|(t, p, s)| route(t, "modbus", p, Some(s))),
            "a register with no width has no values, and n5 is not in the RTU"
        );
    }

    // DNP3: the outstation address picks the server, and an analog input at the address is another point
    let rtu = r#"{"name":"r","host":"e2e-fd","protocol":"dnp3","port":20000,"outstation":10,"points":[
        {"node":"n","read":{"type":"analog-input","address":3},"write":{"type":"analog-output","address":3}}]}"#;
    let outstation = |link: u16, tag: &str| {
        format!(
            "<dnp3-server><endpoint>tcp://127.0.0.3:20000</endpoint><address>{link}</address>\
             <analog-input><address>3</address><tag>in</tag></analog-input>\
             <binary-output><address>3</address><tag>bit</tag></binary-output>\
             <analog-output><address>3</address><tag>{tag}</tag></analog-output></dnp3-server>"
        )
    };
    let comms = outstation(10, "out") + &outstation(11, "other");
    assert_eq!(routes(rtu, &comms), [route("n/write", "dnp3", "out", None)]);
}

// ---- routes, the check command -----------------------------------------------------------------------------------

mod web {
    use axum::body::{to_bytes, Body};
    use axum::http::{Request, StatusCode};
    use axum::Router;
    use clap::Parser;
    use ferrofire::studio::http::router;
    use ferrofire::studio::{state, StudioArgs};
    use serde_json::{json, Value};
    use tower::ServiceExt;

    #[derive(Parser)]
    struct W {
        #[command(flatten)]
        a: StudioArgs,
    }

    pub fn app(range: Option<&str>, token: Option<&str>) -> (Router, std::path::PathBuf) {
        app_with(range, token, true)
    }

    /// `loopback`: start with `--range-allow-loopback`.
    pub fn app_with(
        range: Option<&str>,
        token: Option<&str>,
        loopback: bool,
    ) -> (Router, std::path::PathBuf) {
        let d = super::tmp(&format!(
            "web{}",
            range.is_some() as u8 + 2 * token.is_some() as u8 + 4 * loopback as u8
        ));
        let mut v = vec!["studio", "--dir", d.to_str().unwrap()];
        v.extend(loopback.then_some("--range-allow-loopback"));
        v.extend(range.into_iter().flat_map(|r| ["--range", r]));
        v.extend(token.into_iter().flat_map(|t| ["--token", t]));
        let st = state(&W::parse_from(v).a).unwrap();
        (router(st), d)
    }

    pub async fn call(
        app: &Router,
        method: &str,
        uri: &str,
        body: Option<Value>,
        hdrs: &[(&str, &str)],
    ) -> (StatusCode, Value) {
        let mut r = Request::builder()
            .method(method)
            .uri(uri)
            .header("host", "127.0.0.1:7654");
        if method != "GET" && !hdrs.iter().any(|(k, _)| *k == "content-type") {
            r = r.header("content-type", "application/json");
        }
        for (k, v) in hdrs {
            r = r.header(*k, *v);
        }
        let b = body.map(|b| b.to_string()).unwrap_or_default();
        let resp = app
            .clone()
            .oneshot(r.body(Body::from(b)).unwrap())
            .await
            .unwrap();
        let (p, b) = resp.into_parts();
        let b = to_bytes(b, usize::MAX).await.unwrap();
        (p.status, serde_json::from_slice(&b).unwrap_or(json!(null)))
    }
}

fn studio(extra: &[&str]) -> Result<ferrofire::studio::http::AppState, clap::Error> {
    #[derive(clap::Parser)]
    struct W {
        #[command(flatten)]
        a: ferrofire::studio::StudioArgs,
    }
    let d = tmp(&format!("connect{}", extra.len()));
    let mut v = vec!["studio", "--dir", d.to_str().unwrap()];
    v.extend(extra);
    let a = <W as clap::Parser>::try_parse_from(v)?.a;
    Ok(ferrofire::studio::state(&a).unwrap())
}

#[test]
fn range_connect_flag_connects_at_start() {
    let st = studio(&["--range", SOAP]).unwrap();
    assert!(!st.range.hub.connected());

    let st = studio(&["--range", SOAP, "--range-connect"]).unwrap();
    assert!(st.range.hub.connected());
    // and it polls the loaded range once a page listens, as after the Connect button
    let _page = st.range.hub.client();
    let t = std::time::Instant::now();
    while st.range.hub.events_since(0).1 == 0 {
        assert!(t.elapsed().as_secs() < 30, "no poll");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    st.range.stop();

    let e = studio(&["--range-connect"]).map(drop).unwrap_err();
    assert_eq!(
        e.kind(),
        clap::error::ErrorKind::MissingRequiredArgument,
        "{e}"
    );
}

fn text(p: &str) -> String {
    std::fs::read_to_string(format!("{SOAP}/{p}")).unwrap()
}

#[tokio::test]
async fn get_range_404_without_range() {
    let (app, _) = web::app(None, None);
    let (s, v) = web::call(&app, "GET", "/api/range", None, &[]).await;
    assert_eq!(s, 404);
    assert!(v["error"].as_str().unwrap().contains("--range"));
    let (s, v) = web::call(&app, "POST", "/api/range/reload", Some(json!({})), &[]).await;
    assert_eq!(s, 404);
    assert!(v["error"].as_str().unwrap().contains("--range"));
}

#[tokio::test]
async fn get_range_serves_the_graph() {
    let (app, _) = web::app(Some(SOAP), None);
    let (s, v) = web::call(&app, "GET", "/api/range", None, &[]).await;
    assert_eq!(s, 200);
    assert_eq!(v["name"], "soap");
    // only the provider and the four field devices: the four plain hosts are counted, not listed
    assert_eq!(v["nodes"].as_array().unwrap().len(), 5);
    assert_eq!(v["hidden"], 4);
    assert_eq!(v["edges"].as_array().unwrap().len(), 4);
    assert_eq!(v["health"]["rtu-1"], "unreachable");
    assert_eq!(v["health"].as_object().unwrap().len(), 5);
}

#[tokio::test]
async fn get_range_shows_the_opc_ua_gateway_and_its_rtu_edge() {
    let (app, _) = web::app(Some(E2E), None);
    let (s, v) = web::call(&app, "GET", "/api/range", None, &[]).await;
    assert_eq!(s, 200);
    let hosts: Vec<_> = (v["nodes"].as_array().unwrap().iter())
        .map(|n| n["host"].as_str().unwrap())
        .collect();
    assert!(hosts.contains(&"opc"), "{hosts:?}");
    assert_eq!(v["hidden"], 0);
    assert!(v["edges"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["from"] == "opc" && e["to"] == "e2e-fd"));
    assert_eq!(v["health"]["opc"], "unreachable");
}

#[tokio::test]
async fn get_range_says_which_tags_take_a_value_and_where_a_gateway_write_ends() {
    let (app, _) = web::app(Some(E2E), None);
    let v = web::call(&app, "GET", "/api/range", None, &[]).await.1;
    // the coil of the device takes 0 or 1, and the provider takes what its devices write; the gateway has no provider
    let start = json!({ "start": { "yes_no": true, "min": 0.0, "max": 1.0, "from": "device" } });
    // `e2e-dead` serves no point, so nothing here says what its output takes
    let any = json!({ "start": { "yes_no": false, "min": null, "max": null, "from": "" } });
    assert_eq!(
        v["writable"],
        json!({ "e2e-provider": start, "e2e-fd": start, "e2e-dead": any, "opc": {} })
    );
    let to = json!([{ "gateway": "opc", "tag": "e2e-fd.start", "host": "e2e-fd", "to": "start" }]);
    assert_eq!(v["routes"], to);
}

#[test]
fn a_decoy_is_marked_in_the_topology_or_in_the_scenario() {
    let load = |label: &str, meta: &str| {
        let general = "    - general:\n";
        let topo = TOPO.replace(general, &format!("    - {label}\n      general:\n"));
        assert_ne!(topo, TOPO);
        let r = load_text(&scenario(meta), &topo, &none(), &Reach::default());
        node(&r, "a").decoy
    };
    assert!(load("labels: {decoy: \"true\"}", ""));
    assert!(load("labels: {decoy: true}", ""));
    assert!(load("labels: null", "            decoy: true\n"));
    assert!(!load("labels: {decoy: \"false\"}", ""));
    assert!(!load("labels: {role: decoy}", ""));
}

#[tokio::test]
async fn post_range_refuses_loopback_unless_studio_allows_it() {
    let (app, _) = web::app_with(None, None, false);
    let body = json!({
        "scenario": text("scenario.yaml"),
        "topology": text("topology.yaml"),
        "reach": {"reach": {"rtu-1": "127.0.0.1:2001"}},
    });
    let (s, v) = web::call(&app, "POST", "/api/range", Some(body), &[]).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["reach"]["reach"], json!({}), "{v}");
    assert!(v["issues"].to_string().contains("loopback"), "{v}");
}

#[tokio::test]
async fn post_range_ingests_text() {
    let (app, _) = web::app(None, None);
    let body = json!({
        "scenario": text("scenario.yaml"),
        "topology": text("topology.yaml"),
        "configs": {"rtu-1": text("injects/override/rtu-1_config.xml")},
        "reach": {"reach": {"rtu-1": "127.0.0.1:2001"}},
    });
    let (s, v) = web::call(&app, "POST", "/api/range", Some(body), &[]).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["nodes"].as_array().unwrap().len(), 5);
    assert_eq!(v["reach"]["reach"]["rtu-1"], "127.0.0.1:2001");
    let (s, v) = web::call(&app, "GET", "/api/range", None, &[]).await;
    assert_eq!(s, 200);
    let rtu = v["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["host"] == "rtu-1")
        .unwrap();
    assert_eq!(rtu["config"]["outputs"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn post_range_422_on_bad_yaml() {
    let (app, _) = web::app(None, None);
    let (s, v) = web::call(
        &app,
        "POST",
        "/api/range",
        Some(json!({"scenario": "[", "topology": "x: ["})),
        &[],
    )
    .await;
    assert_eq!(s, 422);
    assert_eq!(v["issues"].as_array().unwrap().len(), 2);
    assert_eq!(web::call(&app, "GET", "/api/range", None, &[]).await.0, 404);
    let (s, _) = web::call(
        &app,
        "POST",
        "/api/range",
        Some(json!({"scenario": 1})),
        &[],
    )
    .await;
    assert_eq!(s, 400);
}

#[tokio::test]
async fn reload_reads_files_again() {
    let d = tmp("reload");
    std::fs::write(d.join("s.yaml"), SC).unwrap();
    std::fs::write(d.join("t.yaml"), TP).unwrap();
    let (app, _) = web::app(Some(d.to_str().unwrap()), None);
    let (_, v) = web::call(&app, "GET", "/api/range", None, &[]).await;
    assert_eq!(v["nodes"].as_array().unwrap().len(), 2);
    assert_eq!(v["hidden"], 3);
    std::fs::write(
        d.join("t.yaml"),
        TP.replace("  - general: {hostname: router}\n", ""),
    )
    .unwrap();
    let (s, v) = web::call(&app, "POST", "/api/range/reload", Some(json!({})), &[]).await;
    assert_eq!(s, 200);
    assert_eq!(v["nodes"].as_array().unwrap().len(), 2);
    assert_eq!(v["hidden"], 2);
    // a directory that no longer holds a range keeps the last good one
    std::fs::remove_file(d.join("t.yaml")).unwrap();
    let (s, v) = web::call(&app, "POST", "/api/range/reload", Some(json!({})), &[]).await;
    assert_eq!(s, 422, "{v}");
    let (_, v) = web::call(&app, "GET", "/api/range", None, &[]).await;
    assert_eq!(v["nodes"].as_array().unwrap().len(), 2);
    std::fs::remove_dir_all(&d).ok();
}

/// A studio started without `--range` can list the ranges in its folder and open one; no other path can be opened.
#[tokio::test]
async fn a_range_in_the_studio_folder_is_found_and_opened() {
    let (app, d) = web::app_with(None, Some("t"), false);
    let key = [("authorization", "Bearer t")];
    let post = |u: &'static str, b: Value| web::call(&app, "POST", u, Some(b), &key);
    let (_, v) = web::call(&app, "GET", "/api/range/found", None, &key).await;
    assert_eq!(v, json!({ "ranges": [], "in": d.to_str().unwrap() }));
    for dir in ["a", "b"] {
        std::fs::create_dir_all(d.join(dir)).unwrap();
        std::fs::write(d.join(dir).join("s.yaml"), SC).unwrap();
        std::fs::write(d.join(dir).join("t.yaml"), TP).unwrap();
    }
    std::fs::create_dir_all(d.join("not-a-range")).unwrap();
    let (_, v) = web::call(&app, "GET", "/api/range/found", None, &key).await;
    let dirs: Vec<_> = (v["ranges"].as_array().unwrap().iter())
        .map(|r| (r["dir"].as_str().unwrap().to_string(), r["open"] == true))
        .collect();
    let at = |x: &str| d.join(x).display().to_string();
    assert_eq!(dirs, [(at("a"), false), (at("b"), false)]);

    // a folder outside the list, also a real range, is refused and nothing is loaded
    for bad in [SOAP, "", "..", "a"] {
        let (s, _) = post("/api/range/open", json!({ "dir": bad })).await;
        assert_eq!(s, 404, "{bad}");
    }
    let (s, _) = web::call(&app, "GET", "/api/range", None, &key).await;
    assert_eq!(s, 404);

    let (s, v) = post("/api/range/open", json!({ "dir": at("b") })).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["connected"], false);
    let (_, v) = web::call(&app, "GET", "/api/range/found", None, &key).await;
    assert_eq!(v["ranges"][0]["open"], false);
    assert_eq!(v["ranges"][1]["open"], true);
    // reload reads the folder that is open now
    let (s, _) = post("/api/range/reload", json!({})).await;
    assert_eq!(s, 200);

    // another range ends the polling of this one
    let (s, _) = post("/api/range/connect", json!({})).await;
    assert_eq!(s, 200);
    let (_, v) = post("/api/range/open", json!({ "dir": at("a") })).await;
    assert_eq!(v["connected"], false);
}

/// The range of `--range` stays in the list, so a person can go back to it.
#[tokio::test]
async fn the_start_range_stays_in_the_list_when_another_one_is_open() {
    let (app, d) = web::app_with(Some(SOAP), None, false);
    std::fs::create_dir_all(d.join("a")).unwrap();
    std::fs::write(d.join("a/s.yaml"), SC).unwrap();
    std::fs::write(d.join("a/t.yaml"), TP).unwrap();
    for dir in [d.join("a").display().to_string(), SOAP.to_string()] {
        let b = json!({ "dir": dir });
        let (s, _) = web::call(&app, "POST", "/api/range/open", Some(b), &[]).await;
        assert_eq!(s, 200, "{dir}");
        let (_, v) = web::call(&app, "GET", "/api/range/found", None, &[]).await;
        let all = v["ranges"].as_array().unwrap();
        assert_eq!(all.len(), 2);
        assert!(all
            .iter()
            .all(|r| (r["open"] == true) == (r["dir"] == json!(dir))));
    }
}

#[tokio::test]
async fn routes_need_the_guard() {
    let (app, _) = web::app(Some(SOAP), Some("sekret"));
    let bearer = [("authorization", "Bearer sekret")];
    for (m, u) in [
        ("GET", "/api/range"),
        ("GET", "/api/range/found"),
        ("POST", "/api/range/reload"),
    ] {
        assert_eq!(web::call(&app, m, u, None, &[]).await.0, 401, "{m} {u}");
        let evil = [
            ("authorization", "Bearer sekret"),
            ("origin", "http://evil.example"),
        ];
        assert_eq!(web::call(&app, m, u, None, &evil).await.0, 403, "{m} {u}");
        let host = web::call(&app, m, u, None, &bearer).await.0;
        assert_eq!(host, 200, "{m} {u}");
    }
    let (s, _) = web::call(&app, "POST", "/api/range", Some(json!({})), &[]).await;
    assert_eq!(s, 401);
    let plain = [
        ("authorization", "Bearer sekret"),
        ("content-type", "text/plain"),
    ];
    assert_eq!(
        web::call(&app, "POST", "/api/range", Some(json!({})), &plain)
            .await
            .0,
        415
    );
}

fn ferrofire(args: &[&str]) -> (i32, String) {
    let o = std::process::Command::new(env!("CARGO_BIN_EXE_ferrofire"))
        .args(args)
        .output()
        .unwrap();
    (
        o.status.code().unwrap(),
        String::from_utf8_lossy(&o.stdout).into_owned(),
    )
}

#[test]
fn cli_check_exit_code_follows_error_diff() {
    let (code, out) = ferrofire(&["studio", "range", "check", "--dir", SOAP]);
    assert_eq!((code, out.as_str()), (0, ""));
    // a bad config.xml is an error-level issue
    let d = tmp("cli");
    for f in ["scenario.yaml", "topology.yaml"] {
        std::fs::copy(format!("{SOAP}/{f}"), d.join(f)).unwrap();
    }
    std::fs::create_dir_all(d.join("injects/override")).unwrap();
    std::fs::write(d.join("injects/override/rtu-1_config.xml"), "<SCEPTRE>").unwrap();
    let (code, out) = ferrofire(&["studio", "range", "check", "--dir", d.to_str().unwrap()]);
    assert_eq!(code, 1);
    assert!(out.starts_with("error rtu-1: config.xml:"), "{out}");
    // a warning alone does not fail the check
    let xml = text("injects/override/rtu-1_config.xml")
        .replace("tcp://172.16.1.2:5555", "tcp://1.1.1.1:5555");
    std::fs::write(d.join("injects/override/rtu-1_config.xml"), xml).unwrap();
    let (code, out) = ferrofire(&["studio", "range", "check", "--dir", d.to_str().unwrap()]);
    assert_eq!(code, 0);
    assert_eq!(
        out,
        "warn rtu-1 output_endpoint: expected tcp://172.16.1.2:5555, got tcp://1.1.1.1:5555\n"
    );
    let (code, _) = ferrofire(&[
        "studio",
        "range",
        "check",
        "--dir",
        "tests/fixtures/range/nope",
    ]);
    assert_eq!(code, 1);
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn start_with_a_bad_range_dir_fails_fast() {
    let (code, _) = ferrofire(&["studio", "--range", "tests/fixtures/range/nope"]);
    assert_eq!(code, 1);
}

/// `studio range tunnel` on a copy of the soap fixture, with `script` as `mm` on the PATH. The fake appends its
/// arguments to `<dir>/calls`.
#[cfg(unix)]
fn tunnel(t: &str, namespace: &str, script: &str) -> (i32, String, String, std::path::PathBuf) {
    tunnel_with(t, namespace, script, &[])
}

#[cfg(unix)]
fn tunnel_with(
    t: &str,
    namespace: &str,
    script: &str,
    more: &[&str],
) -> (i32, String, String, std::path::PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let d = tmp(t);
    for f in ["scenario.yaml", "topology.yaml"] {
        std::fs::copy(format!("{SOAP}/{f}"), d.join(f)).unwrap();
    }
    std::fs::write(d.join("range.yaml"), "# keep me\n").unwrap();
    let mm = d.join("mm");
    let calls = d.join("calls");
    let sh = format!("#!/bin/sh\necho \"$*\" >> {}\n{script}\n", calls.display());
    std::fs::write(&mm, sh).unwrap();
    std::fs::set_permissions(&mm, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:/usr/bin:/bin", d.display());
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ferrofire"))
        .args(["studio", "range", "tunnel", "--host-ip", "192.0.2.10"])
        .args(["--namespace", namespace, "--dir", d.to_str().unwrap()])
        .args(more)
        .env("PATH", path)
        .output()
        .unwrap();
    let text =
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    let calls = std::fs::read_to_string(calls).unwrap_or_default();
    (out.status.code().unwrap(), text, calls, d)
}

#[cfg(unix)]
#[test]
fn cli_tunnel_runs_mm_and_writes_the_reach_map_studio_dials() {
    let (code, out, calls, d) = tunnel("tunnel", "soap", "exit 0");
    assert_eq!(code, 0, "{out}");
    assert!(
        calls.starts_with("namespace soap cc tunnel power-provider 42000 172.16.1.2 5555\n"),
        "{calls}"
    );
    let text = std::fs::read_to_string(d.join("range.yaml")).unwrap();
    assert!(text.starts_with("# keep me\nreach:\n"), "{text}");
    let r = load(&d);
    assert_eq!(r.reach.reach.len(), calls.lines().count());
    assert_eq!(
        r.dial("tcp://172.16.1.2:5555"),
        "tcp://192.0.2.10:42000",
        "{text}"
    );
    let rtu = node(&r, "rtu-1");
    let control = rtu.endpoints.control.clone().unwrap();
    assert_ne!(r.dial(&control), control);
    for (_, ep) in &rtu.endpoints.protocols {
        assert_ne!(&r.dial(ep), ep);
    }
    std::fs::remove_dir_all(&d).ok();
}

/// `mm -e` exits 0 when minimega refuses a command: the text on stderr counts, and that key gets no `reach` entry.
#[cfg(unix)]
#[test]
fn cli_tunnel_reports_a_refused_tunnel_and_keeps_the_rest() {
    let refuse = "case \"$*\" in *power-provider*) echo 'no such client' >&2;; esac";
    let (code, out, calls, d) = tunnel("refused", "soap", refuse);
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains("no such client") && out.contains("1 tunnels failed"),
        "{out}"
    );
    let r = load(&d);
    assert!(!r.reach.reach.contains_key("power-provider"));
    let asked = calls.lines().filter(|l| !l.contains("tunnel list")).count();
    assert_eq!(r.reach.reach.len(), asked - 1);
    std::fs::remove_dir_all(&d).ok();
}

/// The phenix container runs minimega at log level `info`: each command it gets is logged to stderr, also one that
/// works (seen on a real range, 2026-12-25).
#[cfg(unix)]
#[test]
fn cli_tunnel_opens_when_minimega_logs_to_stderr() {
    let logs = r#"cd "$(dirname "$0")"
echo 'INFO main.go:244: got command' >&2
if [ "$5" = list ]; then cat "rows.$6"; else
  echo "h | $5 | 1 | $6 | $7 | $8" >> "rows.$5"
fi"#;
    let (code, out, _, d) = tunnel("logs", "soap", logs);
    assert_eq!(code, 0, "{out}");
    assert!(load(&d).reach.reach.contains_key("power-provider"));
    std::fs::remove_dir_all(&d).ok();
}

/// In a cluster the hosts without the VM answer `vm not found`: `cc tunnel list` says whether one host opened the
/// tunnel. Here no host has `power-provider`.
#[cfg(unix)]
#[test]
fn cli_tunnel_counts_a_cluster_tunnel_that_the_list_shows() {
    let cluster = r#"cd "$(dirname "$0")"
if [ "$5" = list ]; then vm=$6; cat "rows.$vm"; else
  vm=$5
  [ "$vm" = power-provider ] || echo "n1 | $vm | 1 | $6 | $7 | $8" >> "rows.$vm"
fi
echo "Error (n2): vm not found: $vm" >&2"#;
    let (code, out, calls, d) = tunnel("cluster", "soap", cluster);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("1 tunnels failed"), "{out}");
    let r = load(&d);
    assert!(!r.reach.reach.contains_key("power-provider"));
    let opened = calls.lines().filter(|l| !l.contains("tunnel list")).count();
    assert_eq!(r.reach.reach.len(), opened - 1);
    std::fs::remove_dir_all(&d).ok();
}

/// The last port takes one tunnel, which stays in the map; the rest fail. Port 0 is refused.
#[cfg(unix)]
#[test]
fn cli_tunnel_keeps_the_map_when_the_ports_run_out() {
    let (code, out, calls, d) = tunnel_with("ports", "soap", "exit 0", &["--base-port", "65535"]);
    assert_eq!(code, 1, "{out}");
    assert_eq!(calls.lines().count(), 1, "{calls}");
    assert_eq!(load(&d).reach.reach.len(), 1, "{out}");
    std::fs::remove_dir_all(&d).ok();
    let (code, out, calls, d) = tunnel_with("port0", "soap", "exit 0", &["--base-port", "0"]);
    assert_ne!(code, 0, "{out}");
    assert_eq!(calls, "");
    std::fs::remove_dir_all(&d).ok();
}

#[cfg(unix)]
#[test]
fn cli_tunnel_refuses_a_bad_namespace_before_it_runs_mm() {
    let (code, out, calls, d) = tunnel("badns", "soap; reboot", "exit 0");
    assert_eq!(code, 1, "{out}");
    assert_eq!(calls, "");
    std::fs::remove_dir_all(&d).ok();
}

/// Run `data/models/soap.yaml` as a provider and `studio range check --dir <dir>` against it until the check settles.
fn check_soap_provider(dir: &str, want: impl Fn(i32, &str) -> bool) -> (i32, String) {
    let port = ports::free_port();
    let server = format!("tcp://127.0.0.1:{port}");
    let mut p = std::process::Command::new(env!("CARGO_BIN_EXE_ferrofire"))
        .args(["run", "data/models/soap.yaml", "--server", &server])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let (mut code, mut out) = (-1, String::new());
    for _ in 0..40 {
        (code, out) = ferrofire(&[
            "studio", "range", "check", "--dir", dir, "--server", &server,
        ]);
        if want(code, &out) {
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    p.kill().ok();
    p.wait().ok();
    (code, out)
}

/// The soap fixture has no drift: the provider of data/models/soap.yaml serves every tag all four RTU configs name.
#[test]
fn cli_check_of_the_soap_range_against_its_provider_is_clean() {
    let (code, out) = check_soap_provider(SOAP, |c, _| c == 0);
    assert_eq!(code, 0, "{out}");
    assert!(!out.contains("missing_on_provider"), "{out}");
}

/// The fixture with one tag renamed in rtu-3's config: the check exits 1 and names that host.
#[test]
fn cli_check_against_a_live_provider_finds_a_tag_the_model_does_not_serve() {
    let d = tmp("drift");
    let cp = std::process::Command::new("cp")
        .args(["-R", &format!("{SOAP}/."), d.to_str().unwrap()])
        .status()
        .unwrap();
    assert!(cp.success());
    let f = d.join("injects/override/rtu-3_config.xml");
    let xml = std::fs::read_to_string(&f).unwrap();
    assert!(xml.contains("branch-1_243-244.source_mw"));
    std::fs::write(
        &f,
        xml.replace("branch-1_243-244.source_mw", "branch-1_243-244.sauce_mw"),
    )
    .unwrap();
    let (code, out) = check_soap_provider(d.to_str().unwrap(), |c, o| {
        c == 1 && o.contains("missing_on_provider")
    });
    assert_eq!(code, 1, "{out}");
    let missing: Vec<_> = out
        .lines()
        .filter(|l| l.contains("missing_on_provider"))
        .collect();
    assert_eq!(missing.len(), 1, "{out}");
    assert!(missing[0].contains("rtu-3") && missing[0].contains("sauce_mw"));
}

/// The real generated configs of the soap range against the tag list a real provider answers `QUERY=` with, in process:
/// the join and the sync check on real files. There is no drift.
#[test]
fn soap_files_diff_against_bennu() {
    use ferrofire::bennu::{handle, Meta, Shared};
    use ferrofire::model::Model;
    use std::sync::Mutex;
    let m = Model::load(include_str!("../data/models/soap.yaml")).unwrap();
    let (meta, sh) = (Meta::of(&m), Mutex::new(Shared::default()));
    let tags = ferrofire::probe::tag_list(&handle(b"QUERY=", &meta, &sh)).unwrap();
    let q = Query {
        tags: tags.into_iter().collect(),
    };
    let r = load(Path::new(SOAP));
    let items = r.sync(&q);
    // the provider serves far more tags than the four RTUs map: those are info, never an error
    assert!(items.iter().all(|i| i.kind == "provider_unmapped"));
    assert!(!r.has_error(&items));
}

// ---- derived points (infrastructures.yaml and the register counter) --------------------------------------------

/// The points of the hosts in `golden`, one line each: host, protocol, register type, address, name.
fn point_lines(r: &Range, host: &str) -> Vec<String> {
    node(r, host)
        .points
        .iter()
        .map(|p| format!("{host} {} {} {} {}", p.protocol, p.regtype, p.addr, p.name))
        .collect()
}

fn golden(file: &str) -> Vec<String> {
    let t = std::fs::read_to_string(format!("tests/fixtures/range-points/{file}")).unwrap();
    t.lines()
        .filter(|l| !l.starts_with('#'))
        .map(String::from)
        .collect()
}

#[test]
fn soap_points_match_the_hand_built_golden() {
    let r = load(Path::new(SOAP));
    let got: Vec<_> = ["rtu-1", "rtu-2", "rtu-3", "rtu-4"]
        .iter()
        .flat_map(|h| point_lines(&r, h))
        .collect();
    assert_eq!(got, golden("soap.txt"));
    assert!(
        r.issues
            .iter()
            .all(|i| i.severity != "error" && i.severity != "warn"),
        "{:?}",
        r.issues
    );
}

#[test]
fn two_protocols_share_the_counter_per_key() {
    let r = load(Path::new(WATERWAY));
    assert_eq!(point_lines(&r, "rtu-1"), golden("waterway-rtu-1.txt"));
}

#[test]
fn output_flag_follows_the_register_type() {
    let r = load(Path::new(WATERWAY));
    let outs: Vec<_> = node(&r, "rtu-1")
        .points
        .iter()
        .filter(|p| p.output)
        .map(|p| p.addr)
        .collect();
    assert_eq!(outs, [3, 5, 40000, 40001]);
}

#[test]
fn a_host_that_is_not_a_field_device_has_no_points() {
    let r = load(Path::new(SOAP));
    assert!(node(&r, "power-provider").points.is_empty());
}

fn scenario(meta: &str) -> String {
    format!(
        "apiVersion: phenix.sandia.gov/v2\nkind: Scenario\nmetadata:\n  name: t\n  annotations:\n    topology: t\nspec:\n  apps:\n    - name: sceptre\n      hosts:\n        - hostname: a\n          metadata:\n            type: fd-server\n{meta}"
    )
}

const TOPO: &str = "apiVersion: phenix.sandia.gov/v1\nkind: Topology\nmetadata:\n  name: t\nspec:\n  nodes:\n    - general:\n        hostname: a\n      network:\n        interfaces:\n          - name: eth0\n            vlan: exp\n            address: 10.0.0.2\n";

fn derived(meta: &str) -> Range {
    load_text(&scenario(meta), TOPO, &none(), &Reach::default())
}

#[test]
fn an_override_replaces_only_the_lists_it_names_and_the_type_is_trimmed_and_lowercased() {
    let r = derived(
        "            infrastructure: power-transmission\n            dnp3:\n              - {name: g, type: ' Bus ', analog-read: [voltage], binary-read-write: [active]}\n              - {name: inv, type: inverter}\n",
    );
    assert_eq!(
        point_lines(&r, "a"),
        [
            "a dnp3 analog-input 0 g.voltage",
            "a dnp3 binary-input 1 g.active",
            "a dnp3 binary-input 2 g.slack",
            "a dnp3 binary-output 3 g.active",
            "a dnp3 analog-output 4 inv.1",
            "a dnp3 analog-output 5 inv.103",
            "a dnp3 analog-output 6 inv.120",
            "a dnp3 analog-output 7 inv.123",
        ]
    );
}

#[test]
fn counters_start_where_the_app_starts_them_() {
    let r = derived(
        "            infrastructure: hvac\n            iec60870-5-104:\n              - {name: f, type: fan}\n            modbus:\n              - {name: c, type: cooler}\n              - {name: f, type: fan}\n            bacnet:\n              - {name: r, type: room}\n            dnp3-serial:\n              - {name: r, type: room}\n            modbus-serial:\n              - {name: s, type: cooler}\n",
    );
    let got: Vec<_> = node(&r, "a")
        .points
        .iter()
        .map(|p| format!("{} {} {} {}", p.protocol, p.regtype, p.addr, p.name))
        .collect();
    assert_eq!(
        got,
        [
            "bacnet analog-input 0 r.temperature",
            "dnp3-serial analog-input 0 r.temperature",
            "modbus discrete-input 10000 c.on",
            "modbus coil 0 c.turn_on",
            "modbus input-register 30000 f.speed",
            "modbus holding-register 40000 f.change_speed",
            "modbus-serial discrete-input 10001 s.on",
            "modbus-serial coil 1 s.turn_on",
            "iec60870-5-104 analog-input 1 f.speed",
            "iec60870-5-104 analog-output 2 f.change_speed",
        ]
    );
}

#[test]
fn the_infrastructure_name_is_trimmed_and_lowercased() {
    let r = derived(
        "            infrastructure: ' HVAC '\n            dnp3:\n              - {name: r, type: room}\n",
    );
    assert_eq!(node(&r, "a").points.len(), 1);
}

#[test]
fn bad_device_metadata_is_a_warning_on_the_host_and_no_points() {
    for (meta, why) in [
        ("            dnp3:\n              - {name: x, type: bus}\n", "infrastructure"),
        ("            infrastructure: nope\n            dnp3:\n              - {name: x, type: bus}\n", "infrastructure"),
        ("            infrastructure: hvac\n            dnp3:\n              - {name: x, type: bus}\n", "device type"),
        ("            infrastructure: hvac\n            dnp3:\n              - {type: fan}\n", "name"),
        ("            infrastructure: hvac\n            dnp3: nope\n", "dnp3"),
        ("            infrastructure: hvac\n            dnp3:\n              - {name: r, type: room, analog-read: nope}\n", "analog-read"),
    ] {
        let r = derived(meta);
        assert!(node(&r, "a").points.is_empty(), "{meta}");
        let w: Vec<_> = r.issues.iter().filter(|i| i.severity == "warn" && i.host.as_deref() == Some("a")).collect();
        assert_eq!(w.len(), 1, "{meta}: {:?}", r.issues);
        assert!(w[0].msg.contains(why), "{}", w[0].msg);
    }
}

#[test]
fn a_field_device_with_no_protocol_list_has_no_points_and_no_warning() {
    let r = derived("            labels: [x]\n");
    assert!(node(&r, "a").points.is_empty());
    assert!(
        r.issues.iter().all(|i| i.severity == "info"),
        "{:?}",
        r.issues
    );
}
