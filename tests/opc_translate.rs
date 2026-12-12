//! The gateway translation (spec section 7, plan task 3): the two real range files become FD XML that the field device accepts
//! under `--strict`, with every tag of `gateway_tags` declared.

use ferrofire::fd::config::{Config as Fd, Opts};
use ferrofire::fd::proto::REGISTRY;
use ferrofire::model::Kind;
use ferrofire::opc::config::Config;
use ferrofire::opc::translate::{gateway_tags, translate};

fn check(name: &str, json: &str, protocol_tag: &str) {
    let cfg = Config::parse(json).unwrap();
    let (xml, warnings) = translate(&cfg);
    assert!(warnings.is_empty(), "{warnings:?}");
    insta::assert_snapshot!(name, &xml);
    let strict = Opts {
        strict: true,
        ..Opts::default()
    };
    let fd = Fd::parse(&xml, REGISTRY, &strict).unwrap();
    assert_eq!(fd.cycle_ms, 100);
    let (last, clients) = fd.modules.split_last().unwrap();
    assert_eq!(last.0, "opcua-server");
    assert_eq!(clients.len(), cfg.rtus.len());
    assert!(clients.iter().all(|(t, _)| t == protocol_tag));
    let tags = gateway_tags(&cfg);
    let kind = |binary: bool| if binary { Kind::Binary } else { Kind::Analog };
    for (n, p) in tags
        .nodes
        .iter()
        .zip(cfg.rtus.iter().flat_map(|r| &r.points))
    {
        assert_eq!(
            fd.store.kind(&n.read),
            Some(kind(p.read.kind.binary())),
            "{}",
            n.read
        );
        if let (Some(t), Some(w)) = (&n.write, p.write) {
            assert_eq!(fd.store.kind(t), Some(kind(w.kind.binary())), "{t}");
        }
    }
    for (rtu, tag) in &tags.status {
        assert_eq!(fd.store.kind(tag), Some(Kind::Binary), "{rtu}");
    }
    let split = tags
        .nodes
        .iter()
        .filter(|n| n.write.as_deref() != Some(&n.read) && n.write.is_some());
    // every tag exactly once: the strict parse above refuses a tag twice
    assert_eq!(
        fd.store.snapshot().len(),
        tags.nodes.len() + split.count() + tags.status.len()
    );
}

#[test]
fn pump_station_modbus() {
    check(
        "pump_station_modbus",
        include_str!("fixtures/opc/pump-station-modbus.json"),
        "modbus-client",
    );
}

#[test]
fn waterway_dnp3() {
    check(
        "waterway_dnp3",
        include_str!("fixtures/opc/waterway-dnp3.json"),
        "dnp3-client",
    );
}
