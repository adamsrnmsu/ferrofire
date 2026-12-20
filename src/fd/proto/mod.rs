//! Protocol modules (docs/field-device-protocols-plan.md section 2). A module is selected by the tag name of a `<comms>`
//! child, parses its own element, and serves on the shared `Store` until told to stop. To add one: write
//! `proto/<name>.rs` implementing `Module`, add a `REGISTRY` line behind its `proto-<name>` feature, and list its tag in `KNOWN`.

pub mod client;
#[cfg(feature = "proto-dnp3")]
pub mod dnp3;
#[cfg(feature = "external")]
pub mod external;
#[cfg(feature = "proto-iccp")]
pub mod iccp;
#[cfg(feature = "proto-iec104")]
pub mod iec104;
#[cfg(feature = "proto-iec61850")]
pub mod iec61850;
#[cfg(feature = "proto-modbus")]
pub mod modbus;
#[cfg(feature = "proto-mqtt")]
pub mod mqtt;
#[cfg(feature = "proto-opcua")]
pub mod opcua;
pub mod point;
#[cfg(feature = "proto-scpi")]
pub mod scpi;

use super::config::{ConfigError, Opts, Tags};
use super::store::Store;
use roxmltree::Node;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

pub trait Module: Send + 'static {
    /// Parse this module's own `<comms>` child; an error names the key. Map tags with `Tags::mapped`.
    fn parse(node: Node, tags: &mut Tags, opts: &Opts) -> Result<Self, ConfigError>
    where
        Self: Sized;
    /// Serve until `stop`. A bind failure logs and returns; the rest of the device keeps running (stock). Never panics on input.
    fn run(self, store: Store, stop: CancellationToken) -> impl Future<Output = ()> + Send;
}

/// A bitwise reflected CRC-16 (Modbus RTU, DNP3 link): `poly` is the reflected polynomial. The caller complements the result if its CRC does.
#[cfg(any(feature = "proto-modbus", feature = "proto-dnp3"))]
pub fn crc16_reflected(poly: u16, init: u16, data: &[u8]) -> u16 {
    data.iter().fold(init, |mut crc, b| {
        crc ^= u16::from(*b);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                crc >> 1 ^ poly
            } else {
                crc >> 1
            };
        }
        crc
    })
}

/// The text of child `key` (or `default`), which must satisfy `ok`; `rule` says what a name is, for the error.
pub fn name_in(
    n: Node,
    key: &str,
    default: &str,
    ok: fn(&str) -> bool,
    rule: &str,
) -> Result<String, ConfigError> {
    let v = super::config::text(n, key).unwrap_or_else(|| default.to_string());
    if ok(&v) {
        Ok(v)
    } else {
        Err(ConfigError(format!(
            "<{key}> `{}` is not a name ({rule})",
            crate::hint::show(&v)
        )))
    }
}

/// The name of the `<field-device>` this element sits in, the default topic level for the device.
pub fn device_name(n: Node) -> String {
    n.ancestors()
        .find(|a| a.has_tag_name("field-device"))
        .and_then(|d| super::config::text(d, "name"))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "ferrofire".into())
}

/// Reconnect pause of the client modules: 1 s, doubling to 30 s while the peer stays unreachable.
pub const BACKOFF_FIRST: Duration = Duration::from_secs(1);
const BACKOFF_MAX: Duration = Duration::from_secs(30);

/// The pause after a failed session: back to the first once a session got as far as being connected, else doubled up to the cap.
pub fn backoff(pause: Duration, was_up: bool) -> Duration {
    if was_up {
        BACKOFF_FIRST
    } else {
        (pause * 2).min(BACKOFF_MAX)
    }
}

pub type Task = Pin<Box<dyn Future<Output = ()> + Send>>;
/// A parsed module, ready to be spawned on the runtime.
pub type Runner = Box<dyn FnOnce(Store, CancellationToken) -> Task + Send>;
pub type Start = fn(Node<'_, '_>, &mut Tags, &Opts) -> Result<Runner, ConfigError>;

/// Parse a node with module `M` into a `Runner`; what a `REGISTRY` line holds.
pub fn start<M: Module>(node: Node, tags: &mut Tags, opts: &Opts) -> Result<Runner, ConfigError> {
    let m = M::parse(node, tags, opts)?;
    Ok(Box::new(move |store, stop| Box::pin(m.run(store, stop))))
}

/// The protocols compiled into this binary: `<comms>` tag -> starter.
pub static REGISTRY: &[(&str, Start)] = &[
    #[cfg(feature = "proto-dnp3")]
    ("dnp3-server", start::<dnp3::Outstation>),
    #[cfg(feature = "proto-dnp3")]
    ("dnp3-client", start::<dnp3::master::Client>),
    #[cfg(feature = "proto-iec104")]
    ("iec60870-5-104-server", start::<iec104::Server>),
    #[cfg(feature = "proto-iec104")]
    ("iec60870-5-104-client", start::<iec104::Client>),
    #[cfg(feature = "proto-modbus")]
    ("modbus-server", start::<modbus::Server>),
    #[cfg(feature = "proto-modbus")]
    ("modbus-client", start::<modbus::client::Client>),
    #[cfg(feature = "proto-iec61850")]
    ("iec61850-server", start::<iec61850::Server>),
    #[cfg(feature = "proto-iec61850")]
    ("iec61850-rtu", start::<iec61850::subscriber::Rtu>),
    #[cfg(feature = "proto-iccp")]
    ("iccp-server", start::<iccp::Server>),
    #[cfg(feature = "proto-mqtt")]
    ("mqtt-client", start::<mqtt::Client>),
    #[cfg(feature = "proto-opcua")]
    ("opcua-server", start::<opcua::Server>),
    #[cfg(feature = "proto-scpi")]
    ("scpi-server", start::<scpi::Server>),
    #[cfg(feature = "proto-scpi")]
    ("scpi-client", start::<scpi::client::Client>),
    #[cfg(feature = "external")]
    ("external-module", start::<external::External>),
];

/// Whether a started `<comms>` tag runs a compiled module: one in `REGISTRY` other than `<external-module>`. Anything else came
/// from an external module (`<external-module>`, or a stock tag only a module manifest serves), whose stop the device waits for.
pub fn compiled(tag: &str) -> bool {
    tag != "external-module" && REGISTRY.iter().any(|(t, _)| *t == tag)
}

/// Every `<comms>` tag a build can have, and the Cargo feature that provides it.
pub const KNOWN: &[(&str, &str)] = &[
    ("modbus-server", "proto-modbus"),
    ("modbus-client", "proto-modbus"),
    ("dnp3-server", "proto-dnp3"),
    ("dnp3-client", "proto-dnp3"),
    ("iec60870-5-104-server", "proto-iec104"),
    ("iec60870-5-104-client", "proto-iec104"),
    ("bacnet-server", "proto-bacnet"),
    ("bacnet-client", "proto-bacnet"),
    ("iec61850-server", "proto-iec61850"),
    ("iec61850-rtu", "proto-iec61850"),
    ("iccp-server", "proto-iccp"),
    ("mqtt-client", "proto-mqtt"),
    ("opcua-server", "proto-opcua"),
    ("scpi-server", "proto-scpi"),
    ("scpi-client", "proto-scpi"),
    ("external-module", "external"),
];

/// Start the module a `<comms>` child names. `Ok(None)`: a tag nothing knows is warned about and skipped; a tag whose feature is
/// not built in is an error naming the feature.
pub fn start_module(
    tag: &str,
    node: Node,
    tags: &mut Tags,
    opts: &Opts,
    registry: &[(&str, Start)],
) -> Result<Option<Runner>, ConfigError> {
    if let Some((_, start)) = registry.iter().find(|(t, _)| *t == tag) {
        return start(node, tags, opts).map(Some);
    }
    // a compiled module wins; then an installed module whose manifest serves the tag
    #[cfg(feature = "external")]
    if let Some((dir, cmd)) = external::manifest::lookup(tag) {
        let m = external::External::from_element(node, &cmd, &dir, tags, opts)?;
        return Ok(Some(Box::new(move |store, stop| {
            Box::pin(m.run(store, stop))
        })));
    }
    match KNOWN.iter().find(|(t, _)| *t == tag) {
        // no compiled module exists for BACnet: only an installed module can serve it
        Some((_, "proto-bacnet")) => Err(ConfigError(format!(
            "<{tag}> is served only by an installed module (see docs/modules.md), and none serves it"
        ))),
        Some((_, feature)) => Err(ConfigError(format!(
            "<{tag}> needs the `{feature}` feature or an installed module (see docs/modules.md); this binary was built without the feature"
        ))),
        None => {
            opts.warn(format!(
                "unknown <comms> element <{}> skipped",
                crate::hint::show(tag)
            ))?;
            Ok(None)
        }
    }
}

/// The `--list-protocols` text: compiled modules, then the ones this build lacks.
pub fn list(registry: &[(&str, Start)]) -> String {
    let mut out = String::from("compiled:\n");
    for (tag, _) in registry {
        out.push_str(&format!("  {tag}\n"));
    }
    out.push_str("not built:\n");
    for (tag, feature) in KNOWN
        .iter()
        .filter(|(t, _)| !registry.iter().any(|(r, _)| r == t))
    {
        out.push_str(&format!("  {tag} (feature {feature})\n"));
    }
    out
}

/// Shared by the protocol modules' unit tests.
#[cfg(test)]
pub(crate) mod testkit {
    use super::*;
    use crate::model::Kind;

    /// A tag table holding these internal tags.
    pub fn tags(list: &[(&str, Kind)]) -> Tags {
        let mut t = Tags::default();
        for &(n, k) in list {
            t.add_internal(n, k).unwrap();
        }
        t
    }

    /// The message of a config error; the result must be an error.
    pub fn err_of<T>(r: Result<T, ConfigError>) -> String {
        r.err().expect("expected a config error").0
    }
}

#[cfg(test)]
pub mod fake {
    //! A stand-in module for tests: `<fake-server><tag>t</tag></fake-server>` maps an analog tag and, once running, writes 1.0 to it.
    use super::*;
    use crate::model::{Kind, Value};

    pub struct Fake(pub Option<String>);

    impl Module for Fake {
        fn parse(node: Node, tags: &mut Tags, opts: &Opts) -> Result<Self, ConfigError> {
            let tag = super::super::config::require(node, "tag")?;
            Ok(Fake(tags.mapped(&tag, Kind::Analog, opts)?.then_some(tag)))
        }
        async fn run(self, store: Store, stop: CancellationToken) {
            if let Some(t) = &self.0 {
                let _ = store.write(t, Value::Analog(1.0));
            }
            stop.cancelled().await;
        }
    }

    pub static REGISTRY: &[(&str, Start)] = &[("fake-server", start::<Fake>)];
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_shows_compiled_then_missing() {
        assert!(list(&[])
            .starts_with("compiled:\nnot built:\n  modbus-server (feature proto-modbus)\n"));
        let out = list(fake::REGISTRY);
        assert!(
            out.starts_with("compiled:\n  fake-server\nnot built:\n"),
            "{out}"
        );
        let all: Vec<_> = KNOWN.iter().map(|(t, _)| *t).collect();
        let shown = list(&[("dnp3-server", start::<fake::Fake>)]);
        assert!(shown.contains("compiled:\n  dnp3-server\n"));
        assert!(!shown.contains("dnp3-server (feature"));
        assert!(shown.contains("iccp-server (feature proto-iccp)"));
        assert!(all.contains(&"iec61850-server"));
    }

    #[test]
    fn the_pause_doubles_to_a_cap_and_resets_after_a_good_session() {
        let s = Duration::from_secs;
        assert_eq!(backoff(s(1), false), s(2));
        assert_eq!(backoff(s(2), false), s(4));
        assert_eq!(backoff(s(16), false), s(30));
        assert_eq!(backoff(s(30), false), s(30));
        assert_eq!(backoff(s(30), true), s(1));
    }

    #[test]
    fn only_a_registry_module_other_than_external_module_is_compiled() {
        assert!(!compiled("external-module"));
        assert!(!compiled("bacnet-server")); // only a module manifest can serve it
        assert!(!compiled("nonsense"));
        #[cfg(feature = "proto-modbus")]
        assert!(compiled("modbus-server"));
    }

    #[test]
    fn registry_ships_only_what_is_known() {
        assert!(REGISTRY
            .iter()
            .all(|(t, _)| KNOWN.iter().any(|(k, _)| k == t)));
    }

    fn run(tag: &str, registry: &[(&str, Start)], opts: &Opts) -> Result<Option<()>, ConfigError> {
        let xml = format!("<{tag}><tag>x</tag></{tag}>");
        let doc = roxmltree::Document::parse(&xml).unwrap();
        let mut tags = Tags::default();
        tags.add_internal("x", crate::model::Kind::Analog).unwrap();
        start_module(tag, doc.root_element(), &mut tags, opts, registry).map(|r| r.map(|_| ()))
    }

    #[test]
    fn a_registered_tag_starts_a_known_missing_one_names_its_feature_an_unknown_one_is_skipped() {
        let o = Opts::default();
        assert_eq!(run("fake-server", fake::REGISTRY, &o), Ok(Some(())));
        let e = run("dnp3-server", fake::REGISTRY, &o).unwrap_err();
        assert!(
            e.0.contains("<dnp3-server> needs the `proto-dnp3` feature"),
            "{e}"
        );
        assert_eq!(run("whatever-server", fake::REGISTRY, &o), Ok(None));
        let e = run(
            "whatever-server",
            fake::REGISTRY,
            &Opts {
                strict: true,
                ..Opts::default()
            },
        )
        .unwrap_err();
        assert!(
            e.0.contains("unknown <comms> element <whatever-server>"),
            "{e}"
        );
    }

    #[cfg(feature = "external")]
    #[test]
    fn registry_wins_over_a_manifest() {
        external::manifest::tests::global();
        assert!(external::manifest::lookup("fake-server").is_some());
        // the manifest serves `fake-server` too; the compiled module is the one started, and it is not an external one
        assert_eq!(
            run("fake-server", fake::REGISTRY, &Opts::default()),
            Ok(Some(()))
        );
        // the manifest serves `iec60870-5-104-server` too, and the compiled module wins: it parses the element (and refuses this
        // one, which an external module would have taken), and the device does not wait for it as for an external one
        assert!(external::manifest::lookup("iec60870-5-104-server").is_some());
        #[cfg(feature = "proto-iec104")]
        {
            let e = run("iec60870-5-104-server", REGISTRY, &Opts::default()).unwrap_err();
            assert!(e.0.contains("has no <rpoll-rate>"), "{e}");
            assert!(compiled("iec60870-5-104-server"));
        }
    }
}
