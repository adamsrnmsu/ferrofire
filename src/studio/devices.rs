//! The `config.xml` of each RTU and FEP of a diagram (`Diagram::devices`). Every file is loaded as `field-device --strict`
//! loads it before it is returned.

use crate::fd::config::{Config, Opts};
use crate::fd::proto::REGISTRY;
use crate::hint::show;
use crate::model::diagram::devices::{check, number, Device, DeviceKind, DevicePoint};
use crate::model::{Kind, Model};
use crate::studio::actions::TagInfo;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fmt::Write;

/// The register range of a Modbus analog tag that names none and has no write limits: the field device's own.
const RANGE: (f64, f64) = (-1000.0, 2000.0);

/// One point of a device with what the model says about its tag.
struct Entry<'a> {
    tag: &'a str,
    kind: Kind,
    /// Subscribed from the provider.
    published: bool,
    /// Written to the provider.
    writable: bool,
    at: u16,
    min: f64,
    max: f64,
}

fn published(m: &Model, tag: &str) -> Option<Kind> {
    m.tags().find(|(t, _)| *t == tag).map(|(_, k)| k)
}

fn entry<'a>(m: &Model, p: &'a DevicePoint) -> Result<Entry<'a>, String> {
    let (read, spec) = (published(m, &p.tag), m.write_spec(&p.tag));
    // the provider takes a write to a published tag, or to a mode selector: not to any other input
    let writable = m.writable(&p.tag) && (read.is_some() || m.input_modes(&p.tag).is_some());
    let kind = read.or(spec.filter(|_| writable).map(|s| s.kind));
    let kind = kind.ok_or_else(|| {
        let why = match spec {
            Some(_) => "is not published, so the provider takes no write to it: add an output block with this tag, \
                        or add it to the diagram's `publish` list if it has one",
            None => "is not published: it does not exist, or the diagram's `publish` list leaves it out",
        };
        format!("tag `{}` {why}", show(&p.tag))
    })?;
    // XML trims a text and turns CR LF into LF, so the device would name another tag than the provider's
    if p.tag != p.tag.trim() || p.tag.contains(char::is_control) {
        return Err(format!(
            "tag `{}` has a control character, or begins or ends with a space, which a config.xml does not keep",
            show(&p.tag)
        ));
    }
    let declared = spec
        .map(|s| (s.min, s.max))
        .filter(|(a, b)| a.is_finite() && b.is_finite());
    let (min, max) = declared.unwrap_or(RANGE);
    Ok(Entry {
        tag: &p.tag,
        kind,
        published: read.is_some(),
        writable,
        at: p.at.unwrap_or_default(),
        min: p.min.unwrap_or(min),
        max: p.max.unwrap_or(max),
    })
}

/// A Modbus analog register is scaled between `min` and `max`: without a width it serves and writes a wrong value.
fn scalable(protocol: &str, e: &Entry) -> Result<(), String> {
    let wide = e.min.partial_cmp(&e.max) == Some(Ordering::Less) && (e.max - e.min).is_finite();
    if protocol == "modbus" && e.kind == Kind::Analog && !wide {
        return Err(format!(
            "tag `{}`: its Modbus range needs min below max, not min {} and max {}",
            show(e.tag),
            e.min,
            e.max
        ));
    }
    Ok(())
}

fn ranged(d: &Device, entries: &[Entry]) -> Result<(), String> {
    (entries.iter())
        .try_for_each(|e| scalable(&d.protocol, e))
        .map_err(|e| format!("device `{}`: {e}", d.name))
}

fn entries<'a>(m: &Model, d: &'a Device) -> Result<Vec<Entry<'a>>, String> {
    (d.points.iter())
        .map(|p| entry(m, p).map_err(|e| format!("device `{}`: {e}", d.name)))
        .collect()
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn listen(d: &Device) -> &str {
    d.listen.as_deref().unwrap_or(match d.protocol.as_str() {
        "dnp3" => "tcp://0.0.0.0:20000",
        _ => "tcp://0.0.0.0:502",
    })
}

fn port(d: &Device) -> &str {
    listen(d).rsplit_once(':').map_or("", |(_, port)| port)
}

/// Where a FEP connects to reach `rtu`: its `host`, else the address it listens on, else (all addresses) this machine.
fn reached(rtu: &Device) -> (&str, &str) {
    let bound = listen(rtu).trim_start_matches("tcp://");
    let bound = bound.rsplit_once(':').map_or("", |(ip, _)| ip);
    let host = match rtu.host.as_deref().unwrap_or(bound) {
        "localhost" | "0.0.0.0" | "[::]" => "127.0.0.1",
        host => host,
    };
    (host, port(rtu))
}

/// A FEP must reach each RTU it polls, and no other server, at that RTU's address: the second server to bind a port
/// fails and keeps running, so the FEP would read the wrong one.
fn clash(all: &[Device]) -> Result<(), String> {
    for fep in all.iter().filter(|d| d.kind == DeviceKind::Fep) {
        (all.iter().filter(|r| fep.polls.contains(&r.name)))
            .try_for_each(|r| apart(fep, r, all))?;
    }
    Ok(())
}

fn apart(fep: &Device, rtu: &Device, all: &[Device]) -> Result<(), String> {
    let (host, at) = reached(rtu);
    let other = all
        .iter()
        .find(|o| o.kind == DeviceKind::Rtu && o.name != rtu.name && reached(o) == (host, at));
    if let Some(other) = other {
        return Err(format!(
            "device `{}`: it and `{}` are both reached at {host}:{at}: give one another Listen port or address",
            rtu.name, other.name
        ));
    }
    if at == port(fep) && (host == "127.0.0.1" || host == reached(fep).0) {
        return Err(format!(
            "device `{}`: it listens on port {at}, where it also reaches `{}`: give one another Listen port",
            fep.name, rtu.name
        ));
    }
    Ok(())
}

/// The element that maps one point, in a server or a client of `protocol`: as (input, output) for a bit and a number.
fn element(protocol: &str, e: &Entry) -> &'static str {
    let [bit_in, bit_out, number_in, number_out] = match protocol {
        "dnp3" => [
            "binary-input",
            "binary-output",
            "analog-input",
            "analog-output",
        ],
        _ => [
            "discrete-input",
            "coil",
            "input-register",
            "holding-register",
        ],
    };
    match (e.kind, e.writable) {
        (Kind::Binary, false) => bit_in,
        (Kind::Binary, true) => bit_out,
        (Kind::Analog, false) => number_in,
        (Kind::Analog, true) => number_out,
    }
}

/// What a number needs beside its address: DNP3's default variations are integers, so ask for floating point; a Modbus
/// register has the range it is scaled over.
fn number_keys(protocol: &str, e: &Entry) -> String {
    match (protocol, e.kind, e.writable) {
        (_, Kind::Binary, _) => String::new(),
        ("dnp3", _, true) => "<sgvar>Group40Var3</sgvar>".into(),
        ("dnp3", _, false) => "<sgvar>Group30Var5</sgvar><egvar>Group32Var7</egvar>".into(),
        _ => format!(
            "<min-value>{}</min-value><max-value>{}</max-value>",
            e.min, e.max
        ),
    }
}

fn mapping(protocol: &str, e: &Entry) -> String {
    let name = element(protocol, e);
    format!(
        "<{name}><address>{}</address><tag>{}</tag>{}</{name}>",
        e.at,
        escape(e.tag),
        number_keys(protocol, e)
    )
}

/// The event log of one module of a device; `sink` replaces it for the check, which must leave no file behind.
fn log(d: &Device, module: &str, sink: Option<&str>) -> String {
    let path = sink.map_or_else(|| format!("{}-{module}.log", d.name), String::from);
    format!("<event-logging>{path}</event-logging>")
}

fn server(d: &Device, entries: &[Entry], sink: Option<&str>) -> String {
    let module = format!("{}-server", d.protocol);
    let mut out = format!(
        "      <{module}>\n        <endpoint>{}</endpoint>\n        {}\n",
        listen(d),
        log(d, &module, sink)
    );
    if d.protocol == "dnp3" {
        let _ = writeln!(
            out,
            "        <address>{}</address>",
            d.address.unwrap_or(10)
        );
    }
    for e in entries {
        let _ = writeln!(out, "        {}", mapping(&d.protocol, e));
    }
    let _ = writeln!(out, "      </{module}>");
    out
}

/// The `<input>` or `<output>` of an RTU: the provider endpoint and the points it subscribes to or writes.
fn section(out: &mut String, name: &str, endpoint: &str, id: char, entries: &[&Entry]) {
    if entries.is_empty() {
        return;
    }
    let _ = writeln!(out, "    <{name}>\n      <endpoint>{endpoint}</endpoint>");
    for e in entries {
        let kind = kind_name(e.kind);
        let _ = writeln!(
            out,
            "      <{kind}><id>{id}{}</id><name>{}</name></{kind}>",
            e.at,
            escape(e.tag)
        );
    }
    let _ = writeln!(out, "    </{name}>");
}

/// `binary` or `analog`, as a config names a kind.
fn kind_name(k: Kind) -> String {
    format!("{k:?}").to_lowercase()
}

fn document(d: &Device, body: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<SCEPTRE>\n  <field-device>\n    <name>{}</name>\n    <cycle-time>200</cycle-time>\n{body}  </field-device>\n</SCEPTRE>\n",
        d.name
    )
}

fn rtu(d: &Device, entries: &[Entry], sink: Option<&str>) -> String {
    let mut body = String::from("    <tags>\n");
    for e in entries {
        let _ = writeln!(
            body,
            "      <external-tag><name>{}</name><io>{}{}</io><type>{}</type></external-tag>",
            escape(e.tag),
            if e.writable { 'O' } else { 'I' },
            e.at,
            kind_name(e.kind)
        );
    }
    let _ = write!(
        body,
        "    </tags>\n    <comms>\n{}    </comms>\n",
        server(d, entries, sink)
    );
    let read: Vec<_> = entries.iter().filter(|e| e.published).collect();
    let written: Vec<_> = entries.iter().filter(|e| e.writable).collect();
    let publish = d.publish.as_deref();
    let publish = publish.unwrap_or(crate::transport::DEFAULT_PUBLISH);
    section(&mut body, "input", &escape(publish), 'I', &read);
    let server = d.server.as_deref().unwrap_or("tcp://127.0.0.1:5555");
    section(&mut body, "output", &escape(server), 'O', &written);
    document(d, &body)
}

/// The connection of a FEP to one RTU.
fn connection(rtu: &Device, entries: &[Entry]) -> String {
    let p = rtu.protocol.as_str();
    let (host, port) = reached(rtu);
    let mut out =
        format!("        <{p}-connection>\n          <endpoint>tcp://{host}:{port}</endpoint>\n");
    if p == "dnp3" {
        let _ = writeln!(
            out,
            "          <address>{}</address>",
            rtu.address.unwrap_or(10)
        );
    }
    for e in entries {
        let _ = writeln!(out, "          {}", mapping(p, e));
    }
    let _ = writeln!(out, "        </{p}-connection>");
    out
}

/// The client of a FEP for the polled RTUs of one protocol, empty when there is none.
fn client(
    fep: &Device,
    protocol: &str,
    rtus: &[(&Device, Vec<Entry>)],
    sink: Option<&str>,
) -> String {
    let connections: String = (rtus.iter())
        .filter(|(r, _)| r.protocol == protocol)
        .map(|(r, e)| connection(r, e))
        .collect();
    if connections.is_empty() {
        return connections;
    }
    let module = format!("{protocol}-client");
    // master address 1 is the only one an outstation answers
    let master = match protocol {
        "dnp3" => "        <address>1</address>\n        <scan-rate>1</scan-rate>\n",
        _ => "",
    };
    format!(
        "      <{module}>\n        <mode>fep</mode>\n        {}\n{master}{connections}      </{module}>\n",
        log(fep, &module, sink)
    )
}

/// A FEP: the clients first, so that their tags exist when the server maps them.
fn fep(
    m: &Model,
    d: &Device,
    all: &[Device],
    entries: &[Entry],
    sink: Option<&str>,
) -> Result<String, String> {
    let rtus: Vec<_> = (d.polls.iter())
        .filter_map(|n| all.iter().find(|r| r.name == *n))
        .map(|r| Ok((r, self::entries(m, r)?)))
        .collect::<Result<_, String>>()?;
    let mut seen = BTreeMap::new();
    for (r, es) in &rtus {
        for e in es {
            if let Some(first) = seen.insert(e.tag, &r.name) {
                return Err(format!(
                    "device `{}`: tag `{}` is on both `{first}` and `{}`",
                    d.name,
                    show(e.tag),
                    r.name
                ));
            }
        }
    }
    // the server scales a register as the RTU it came from does
    let ranges: BTreeMap<_, _> = (rtus.iter().flat_map(|(_, es)| es))
        .map(|e| (e.tag, (e.min, e.max)))
        .collect();
    let served: Vec<Entry> = (entries.iter())
        .map(|e| {
            let &(min, max) = ranges.get(e.tag).unwrap_or(&(e.min, e.max));
            Entry { min, max, ..*e }
        })
        .collect();
    ranged(d, &served)?;
    let body = format!(
        "    <comms>\n{}{}{}    </comms>\n",
        client(d, "modbus", &rtus, sink),
        client(d, "dnp3", &rtus, sink),
        server(d, &served, sink)
    );
    Ok(document(d, &body))
}

fn render(m: &Model, d: &Device, all: &[Device], sink: Option<&str>) -> Result<String, String> {
    let entries = entries(m, d)?;
    match d.kind {
        DeviceKind::Rtu => ranged(d, &entries).map(|()| rtu(d, &entries, sink)),
        DeviceKind::Fep => fep(m, d, all, &entries, sink),
    }
}

/// The `config.xml` of every device, by name, each one checked by the field device's own loader in strict mode.
pub fn configs(m: &Model, devices: &[Device]) -> Result<BTreeMap<String, String>, String> {
    check(devices)?;
    // a hand-written diagram may lack numbers and a FEP's points
    let all = number(devices.to_vec(), &[]);
    check(&all)?;
    clash(&all)?;
    let strict = Opts {
        strict: true,
        ..Opts::default()
    };
    (all.iter())
        .map(|d| {
            let checked = render(m, d, &all, Some("/dev/null"))?;
            Config::parse(&checked, REGISTRY, &strict)
                .map_err(|e| format!("device `{}`: {e}", d.name))?;
            Ok((d.name.clone(), render(m, d, &all, None)?))
        })
        .collect()
}

/// The tags of `m` a device can serve, `writable` as its provider takes it: the published ones and the mode selectors.
pub fn servable(m: &Model, tags: Vec<TagInfo>) -> Vec<TagInfo> {
    (tags.into_iter())
        .filter_map(|t| {
            let writable = entry(m, &DevicePoint::of(&t.tag)).ok()?.writable;
            Some(TagInfo { writable, ..t })
        })
        .collect()
}

/// What is wrong with the devices, one message for each: a tag that is gone, or what `check` refuses.
pub fn problems(m: &Model, devices: &[Device]) -> Vec<String> {
    let gone = (devices.iter())
        .filter(|d| d.kind == DeviceKind::Rtu)
        .flat_map(|d| {
            (d.points.iter())
                .filter_map(|p| entry(m, p).and_then(|e| scalable(&d.protocol, &e)).err())
                .map(|e| format!("device `{}`: {e}", d.name))
        });
    let refused = [check(devices), clash(devices)];
    (refused.into_iter().filter_map(Result::err))
        .chain(gone)
        .collect()
}
