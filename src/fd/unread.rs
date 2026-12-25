//! Tags that a SCADA write reaches nobody through (ferrofire-mjj): no `<output>` or `<command>` lists the point, and no
//! `<logic>`, `<ladder>` or client uses the tag. The write is handled as before; the device only says so, once at load
//! for the tags a protocol mapping makes writable and once at the first write of each.

use super::config::{child, flag, text};
use super::store::Layout;
use crate::hint::show;
use roxmltree::Node;
use std::collections::{BTreeMap, HashSet};

/// What becomes of a write to an unread tag.
const LOCAL: &str = "stays in the field device";
const UNSENT: &str = "is never sent and never takes effect";
const FIRST_OUTPUT: &str = "is sent by the first <output> that the provider answers";

/// Tag -> what becomes of a write to it.
pub type Unread = BTreeMap<String, &'static str>;

/// Every tag of `layout` that neither a point owner nor `used` (`<logic>`, `<ladder>`) nor a client element takes.
pub fn find(fd: Node, layout: &Layout, used: &[&str], outputs: bool) -> Unread {
    let owned: HashSet<&String> = (layout.points.iter())
        .filter(|(_, _, o)| o.is_some())
        .map(|(n, _, _)| n)
        .collect();
    let mut used: HashSet<&str> = used.iter().copied().collect();
    used.extend(
        comms(fd)
            .filter(|n| n.has_tag_name("tag") || n.has_tag_name("status-tag"))
            .filter(|n| in_client(*n))
            .filter_map(|n| n.text().map(str::trim)),
    );
    let fate = if outputs { FIRST_OUTPUT } else { UNSENT };
    let internal = layout.internal.iter().map(|(t, _)| (t, LOCAL));
    let external = (layout.external.iter())
        .filter(|(_, p)| !owned.contains(p))
        .map(|(t, _)| (t, fate));
    internal
        .chain(external) // a name that is both is external
        .filter(|(t, _)| !used.contains(t.as_str()))
        .map(|(t, why)| (t.clone(), why))
        .collect()
}

/// The load warnings: the unread tags a `<comms>` mapping lets a peer write, one line for each fate.
pub fn warnings(fd: Node, unread: &Unread) -> Vec<String> {
    let writable: HashSet<String> = comms(fd)
        .filter(|n| !in_client(*n))
        .filter_map(writable_tag)
        .collect();
    let mut by_fate = BTreeMap::<&str, Vec<String>>::new();
    for (tag, why) in unread.iter().filter(|(t, _)| writable.contains(*t)) {
        by_fate
            .entry(why)
            .or_default()
            .push(format!("`{}`", show(tag)));
    }
    by_fate
        .into_iter()
        .map(|(why, tags)| {
            format!(
                "writable tags that no <output>, <command>, <logic>, <ladder> or client uses, a write to them {why}: {}",
                tags.join(", ")
            )
        })
        .collect()
}

/// Every element under `<comms>`.
fn comms<'a, 'i>(fd: Node<'a, 'i>) -> impl Iterator<Item = Node<'a, 'i>> {
    (child(fd, "comms").into_iter())
        .flat_map(|c| c.descendants())
        .filter(Node::is_element)
}

/// Whether `n` belongs to a module that polls or subscribes a device below this one. `<mqtt-client>` serves the SCADA side.
fn in_client(n: Node) -> bool {
    n.ancestors().any(|a| {
        let name = a.tag_name().name();
        name == "iec61850-rtu" || (name.ends_with("-client") && name != "mqtt-client")
    })
}

/// The tag the mapping element `n` lets a peer write.
fn writable_tag(n: Node) -> Option<String> {
    match n.tag_name().name() {
        "coil" | "holding-register" | "binary-output" | "analog-output" => text(n, "tag"),
        "point" if flag(n, "writable", false).is_ok_and(|w| w) => text(n, "tag"),
        "node" => text(n, "write-tag"),
        "data-state" | "data-real" | "data-discrete" => iccp_written(n),
        _ => None,
    }
}

/// An ICCP data object's tag when the `<write>` list of a `<peer>` takes it.
fn iccp_written(object: Node) -> Option<String> {
    let tag = text(object, "tag")?;
    let name = text(object, "name").unwrap_or_else(|| tag.clone());
    (object.parent()?.children())
        .filter(|p| p.has_tag_name("peer"))
        .filter_map(|p| text(p, "write"))
        .any(|list| {
            list.split([',', ' ', '\n', '\t', '\r'])
                .any(|w| w == "*" || w == name)
        })
        .then_some(tag)
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::fd::config::{Config, Opts};
    use crate::fd::proto::fake;
    use crate::model::Value;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct Sink(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for Sink {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// Load `body` as a device, run `f` on it and return what was logged.
    fn logged(body: &str, f: impl FnOnce(&Config)) -> String {
        let xml = format!("<field-device><name>d</name>{body}</field-device>");
        capture(|| f(&Config::parse(&xml, fake::REGISTRY, &Opts::default()).unwrap()))
    }

    /// What `f` logs on this thread.
    pub(crate) fn capture(f: impl FnOnce()) -> String {
        let sink = Sink::default();
        let to = sink.clone();
        let sub = tracing_subscriber::fmt()
            .with_writer(move || to.clone())
            .finish();
        tracing::subscriber::with_default(sub, f);
        let bytes = sink.0.lock().unwrap().clone();
        String::from_utf8(bytes).unwrap()
    }

    fn internal(names: &str) -> String {
        names
            .split(' ')
            .map(|n| format!("<internal-tag><name>{n}</name><value>0</value></internal-tag>"))
            .collect()
    }

    fn external(tag: &str, io: &str) -> String {
        format!("<external-tag><name>{tag}</name><io>{io}</io><type>analog</type></external-tag>")
    }

    const IN: &str =
        "<input><endpoint>udp://a</endpoint><analog><id>I</id><name>i</name></analog></input>";
    const OUT: &str =
        "<output><endpoint>tcp://x</endpoint><analog><id>O</id><name>o</name></analog></output>";

    /// Every mapping shape that can write, and a client that takes what it names.
    const MAPS: &str = "<comms><fake-server><tag>lost</tag>\
        <coil><tag>coil</tag></coil><holding-register><tag>hold</tag></holding-register>\
        <binary-output><tag>bo</tag></binary-output><analog-output><tag>ao</tag></analog-output>\
        <point><tag>pt</tag><writable>true</writable></point><point><tag>ro</tag></point>\
        <binary-input><tag>bin</tag></binary-input><node><tag>x</tag><write-tag>node</write-tag></node>\
        <data-state><tag>all</tag></data-state><peer><write>*</write></peer>\
        <coil><tag>polled</tag></coil><coil><tag>up</tag></coil><coil><tag>goose</tag></coil>\
        <coil><tag>read</tag></coil><coil><tag>set</tag></coil><coil><tag>out</tag></coil>\
        <modbus-client><coil><tag>polled</tag></coil><status-tag>up</status-tag></modbus-client>\
        <iec61850-rtu><tag>goose</tag></iec61850-rtu>\
        </fake-server></comms>";

    #[test]
    fn the_load_warning_names_the_writable_tags_nothing_uses() {
        let tags = internal("lost coil hold bo ao pt ro bin node all polled up goose read set");
        let body = format!(
            "{IN}{OUT}<tags>{tags}{}{}</tags><logic>set = abs(-read) + 0</logic>{MAPS}",
            external("in", "I"),
            external("out", "O"),
        );
        let log = logged(&body, |_| {});
        assert!(
            log.contains(
                "stays in the field device: `all`, `ao`, `bo`, `coil`, `hold`, `node`, `pt`\n"
            ),
            "{log}"
        );
        assert!(!log.contains("<output>: "), "{log}"); // `in` has no writable mapping
    }

    #[test]
    fn an_unowned_point_says_where_its_write_goes() {
        let map =
            "<comms><fake-server><tag>in</tag><coil><tag>in</tag></coil></fake-server></comms>";
        let body = format!("{IN}<tags>{}</tags>{map}", external("in", "I"));
        let log = logged(&body, |_| {});
        assert!(
            log.contains("is never sent and never takes effect: `in`"),
            "{log}"
        );
        let log = logged(&format!("{OUT}{body}"), |_| {});
        assert!(
            log.contains("is sent by the first <output> that the provider answers: `in`"),
            "{log}"
        );
    }

    #[test]
    fn a_peer_list_without_the_object_leaves_it_read_only() {
        let map = "<comms><fake-server><tag>a</tag><data-real><tag>a</tag><name>MW</name></data-real>\
            <data-real><tag>b</tag></data-real><peer><write>MW other</write></peer></fake-server></comms>";
        let log = logged(&format!("<tags>{}</tags>{map}", internal("a b")), |_| {});
        assert!(log.contains("stays in the field device: `a`\n"), "{log}");
    }

    #[test]
    fn the_first_write_to_an_unread_tag_logs_one_line() {
        let body = format!(
            "{OUT}<tags>{}{}</tags><logic>set = read</logic>",
            internal("lost read set"),
            external("out", "O"),
        );
        let log = logged(&body, |c| {
            for tag in ["lost", "read", "set", "out"] {
                c.store.write(tag, Value::Analog(1.0)).unwrap();
            }
            c.store
                .write_via("lost", Value::Analog(2.0), "me", "tui")
                .unwrap();
            assert!(c.store.write("lost", Value::Binary(true)).is_err());
        });
        assert_eq!(log.matches("first write to").count(), 1, "{log}");
        assert!(log.contains("first write to `lost`"), "{log}");
        assert!(log.contains("stays in the field device"), "{log}");
    }

    #[test]
    fn a_tag_the_ladder_is_wired_to_is_in_use() {
        let dir = std::env::temp_dir().join(format!("ff-unread-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let program = "vars:
  - {name: start, address: '%IX0.0', type: BOOL}
  - {name: motor, address: '%QX0.0', type: BOOL}
rungs:
  - - {contact: start}
    - {coil: motor}
";
        std::fs::write(dir.join("p.yaml"), program).unwrap();
        let tags: String = ["start", "motor", "lost"]
            .iter()
            .map(|n| format!("<internal-tag><name>{n}</name><status>false</status></internal-tag>"))
            .collect();
        let map = "<comms><fake-server><tag>x</tag><coil><tag>start</tag></coil>\
            <coil><tag>motor</tag></coil><coil><tag>lost</tag></coil></fake-server></comms>";
        let xml = format!(
            "<field-device><name>d</name><tags>{tags}</tags><ladder><file>p.yaml</file></ladder>{map}</field-device>"
        );
        let log = capture(|| {
            Config::parse_in(&xml, &dir, fake::REGISTRY, &Opts::default()).unwrap();
        });
        assert!(log.contains("stays in the field device: `lost`\n"), "{log}");
        // without the program loaded, what it uses is not known: say nothing
        let log = capture(|| {
            Config::parse(&xml, fake::REGISTRY, &Opts::default()).unwrap();
        });
        assert!(!log.contains("writable tags"), "{log}");
    }
}
