//! The points of a field device, derived from its scenario metadata the way the SCEPTRE app derives them, so Studio can
//! show them before any `config.xml` exists. The device type table is `infrastructures.yaml`. The address counter is the
//! app's `Register`: one counter per protocol for DNP3, BACnet and IEC 104, and one per register type for Modbus. The
//! counters run across all the devices of the host.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::OnceLock;

const TABLE: &str = include_str!("infrastructures.yaml");
/// The four field lists of a device type, in the order the app numbers them.
const FIELDS: [(&str, &str, &str); 4] = [
    ("analog-read", "analog-input", "input-register"),
    ("analog-read-write", "analog-output", "holding-register"),
    ("binary-read", "binary-input", "discrete-input"),
    ("binary-read-write", "binary-output", "coil"),
];
/// The protocol keys the app reads, in the order it reads them. Each starts its own counter, but `modbus-serial` shares
/// the counters of `modbus`.
const PROTOCOLS: [(&str, u32); 6] = [
    ("bacnet", 0),
    ("dnp3", 0),
    ("dnp3-serial", 0),
    ("modbus", 0),
    ("modbus-serial", 0),
    ("iec60870-5-104", 1),
];
/// Where each Modbus register type starts.
const MODBUS_START: [(&str, u32); 4] = [
    ("input-register", 30000),
    ("holding-register", 40000),
    ("discrete-input", 10000),
    ("coil", 0),
];

/// One point of a field device: `<device>.<field>` and where the protocol serves it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Point {
    pub name: String,
    /// A writable register (`<output>` in a `config.xml`).
    pub output: bool,
    pub protocol: String,
    pub regtype: &'static str,
    pub addr: u32,
}

#[derive(Deserialize)]
struct Infra {
    devices: BTreeMap<String, BTreeMap<String, Value>>,
}

fn table() -> &'static BTreeMap<String, Infra> {
    static T: OnceLock<BTreeMap<String, Infra>> = OnceLock::new();
    T.get_or_init(|| serde_saphyr::from_str(TABLE).expect("infrastructures.yaml parses"))
}

fn field_name(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), String::from)
}

/// The points of the field device with scenario metadata `meta`. No protocol list means no points. A bad device is an
/// error that names it. The app also fails on a `dnp3-serial` list when the host has no serial interface. Studio does not
/// check that.
pub fn derive(meta: &BTreeMap<String, Value>) -> Result<Vec<Point>, String> {
    let lists: Vec<_> = PROTOCOLS
        .iter()
        .filter_map(|(p, start)| Some((*p, *start, meta.get(*p)?)))
        .collect();
    if lists.is_empty() {
        return Ok(vec![]);
    }
    let name = meta
        .get("infrastructure")
        .and_then(Value::as_str)
        .ok_or("metadata has no infrastructure")?;
    let name = name.trim().to_lowercase();
    let infra = table()
        .get(&name)
        .ok_or(format!("infrastructure `{name}` is not supported"))?;
    let mut next: BTreeMap<&str, u32> = MODBUS_START.into_iter().collect();
    let mut points = vec![];
    for (proto, start, devices) in lists {
        next.insert(proto, start);
        for d in devices
            .as_array()
            .ok_or(format!("{proto} must be a list"))?
        {
            let spec = spec_of(infra, &name, proto, d)?;
            points.extend(device_points(proto, d, spec, &mut next));
        }
    }
    Ok(points)
}

/// The table entry of one device of a protocol list. The device needs a `name` and a known `type`.
fn spec_of<'a>(
    infra: &'a Infra,
    name: &str,
    proto: &str,
    d: &Value,
) -> Result<&'a BTreeMap<String, Value>, String> {
    let text = |k: &str| d.get(k).and_then(Value::as_str);
    let dev = text("name").ok_or(format!("a {proto} device has no name"))?;
    let typ = text("type").ok_or(format!("{proto} device `{dev}` has no type"))?;
    if let Some((f, ..)) = FIELDS
        .iter()
        .find(|(f, ..)| d.get(f).is_some_and(|v| !v.is_array()))
    {
        return Err(format!("{proto} device `{dev}`: {f} must be a list"));
    }
    let typ = typ.trim().to_lowercase();
    (infra.devices.get(&typ)).ok_or(format!("device type `{typ}` is not valid for {name}"))
}

/// The points of one device, numbered from the host counters in `next`.
fn device_points<'a>(
    proto: &'a str,
    d: &Value,
    spec: &BTreeMap<String, Value>,
    next: &mut BTreeMap<&'a str, u32>,
) -> Vec<Point> {
    let is_modbus = proto.starts_with("modbus");
    let dev = d["name"].as_str().unwrap_or_default();
    let mut points = vec![];
    for (field, analog, mb) in FIELDS {
        let regtype = if is_modbus { mb } else { analog };
        let key = if is_modbus { regtype } else { proto };
        let fields = d.get(field).or(spec.get(field)).and_then(Value::as_array);
        for f in fields.into_iter().flatten() {
            let addr = next.entry(key).or_default();
            points.push(Point {
                name: format!("{dev}.{}", field_name(f)),
                output: field.ends_with("-write"),
                protocol: proto.into(),
                regtype,
                addr: *addr,
            });
            *addr += 1;
        }
    }
    points
}
