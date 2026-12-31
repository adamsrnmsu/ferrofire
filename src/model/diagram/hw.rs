//! Lowering of the hardware blocks (`modbus_device`, its presets `labjack_t4` and `arduino_modbus`, and `sel_ams`): each becomes
//! one entry of the v1 `hardware:` key, named by the block id, so a point is the symbol `id.point` as there. A point with `dir: in` (device
//! to model) is an output port of the block, one with `dir: out` an input port; `ok` and `age_ms` are output ports too.

use super::{num, text, Block, Diagram, Dir, Doc, Param, Port, PortKind};
use crate::hw::{Dir as PDir, Point, Table, Ty, WordOrder};
use crate::model::{timeout_default, AmsDef, ChannelDef, HwDef, Ordered, PointDef, Src};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// One entry of a `modbus_device`'s `points` as the diagram file writes it; everything but `name` and `address` is optional
/// (table `holding`, type `bit` on a coil or discrete input else `u16`, order `big`, dir `in`, initial and safe 0).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PointParam {
    name: String,
    address: u16,
    table: Option<String>,
    #[serde(rename = "type")]
    ty: Option<String>,
    order: Option<String>,
    dir: Option<String>,
    initial: Option<f64>,
    safe: Option<f64>,
    /// An `out` point is held to `min..max` before it is written (one side may be left out).
    min: Option<f64>,
    max: Option<f64>,
}

/// One entry of a `sel_ams`'s `channels`. All three are required; they are `Option` so that a missing one is reported with the
/// block's name, not as "no variant matched".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChannelParam {
    ch: Option<f64>,
    scale: Option<f64>,
    max: Option<f64>,
}

pub(super) fn is_hw(ty: &str) -> bool {
    super::group(ty) == "hardware"
}

/// A device as a block describes it: what `hardware:` needs apart from the expressions of the `out` points.
struct Dev {
    endpoint: String,
    unit_id: u8,
    period_ms: u64,
    watchdog: bool,
    points: Vec<Point>,
}

fn pt(name: &str, table: Table, address: u16, ty: Ty, dir: PDir) -> Point {
    Point {
        name: name.to_string(),
        table,
        address,
        ty,
        order: WordOrder::Big,
        dir,
        initial: 0.0,
        safe: 0.0,
        limit: None,
    }
}

/// `pt` held to `lo..=hi`.
fn held(p: Point, lo: f64, hi: f64) -> Point {
    Point {
        limit: Some((lo, hi)),
        ..p
    }
}

/// `n` float32 points `<prefix>0..` of `table`, two registers apart from `address`.
fn floats(prefix: &str, n: u16, table: Table, address: u16, dir: PDir) -> Vec<Point> {
    (0..n)
        .map(|i| {
            pt(
                &format!("{prefix}{i}"),
                table,
                address + 2 * i,
                Ty::F32,
                dir,
            )
        })
        .collect()
}

/// The LabJack T4's map (docs/hil.md): AIN0..3 float32 at 0, 2, 4, 6; DAC0, DAC1 float32 at 1000, 1002; FIO4..7 uint16 at 2004..2007.
fn t4_points(dirs: &[PDir]) -> Vec<Point> {
    let mut v = floats("ain", 4, Table::Holding, 0, PDir::In);
    // the T4's DACs give 0 to 5 V
    v.extend(
        floats("dac", 2, Table::Holding, 1000, PDir::Out)
            .into_iter()
            .map(|p| held(p, 0.0, 5.0)),
    );
    for (i, d) in dirs.iter().enumerate() {
        let n = 4 + i as u16;
        v.push(pt(
            &format!("fio{n}"),
            Table::Holding,
            2000 + n,
            Ty::U16,
            *d,
        ));
    }
    v
}

/// The UNO Q's map (examples/hardware/arduino): A0..A3 float32 volts in input registers at 0, 2, 4, 6; DAC0 float32 volts at 1000 (holding);
/// D2..D5 discrete inputs at 2002..2005; D6..D9 coils at 2006..2009.
fn uno_points() -> Vec<Point> {
    let mut v = vec![];
    for i in 0..4u16 {
        v.push(pt(&format!("a{i}"), Table::Input, 2 * i, Ty::F32, PDir::In));
    }
    // the sketch holds the DAC to 0..3.3 V (examples/hardware/arduino/README.md)
    v.push(held(
        pt("dac0", Table::Holding, 1000, Ty::F32, PDir::Out),
        0.0,
        3.3,
    ));
    for n in 2..6u16 {
        v.push(pt(
            &format!("d{n}"),
            Table::Discrete,
            2000 + n,
            Ty::Bit,
            PDir::In,
        ));
    }
    for n in 6..10u16 {
        v.push(pt(
            &format!("d{n}"),
            Table::Coil,
            2000 + n,
            Ty::Bit,
            PDir::Out,
        ));
    }
    v
}

fn parse_table(s: &str) -> Option<Table> {
    Some(match s {
        "coil" => Table::Coil,
        "discrete" => Table::Discrete,
        "holding" => Table::Holding,
        "input" => Table::Input,
        _ => return None,
    })
}
fn parse_ty(s: &str) -> Option<Ty> {
    Some(match s {
        "bit" => Ty::Bit,
        "u16" => Ty::U16,
        "i16" => Ty::I16,
        "u32" => Ty::U32,
        "i32" => Ty::I32,
        "f32" => Ty::F32,
        _ => return None,
    })
}
fn parse_dir(s: &str) -> Option<PDir> {
    match s {
        "in" => Some(PDir::In),
        "out" => Some(PDir::Out),
        _ => None,
    }
}

/// `initial` and `safe` of a point must lie in the range of its type (and so be finite); `min` and `max` must be in order.
/// Returns the point's limit.
fn fits(b: &Block, p: &PointParam, ty: Ty) -> Result<Option<(f64, f64)>, String> {
    let (lo, hi) = match ty {
        Ty::Bit => (0.0, 1.0),
        Ty::U16 => (0.0, 65535.0),
        Ty::I16 => (-32768.0, 32767.0),
        Ty::U32 => (0.0, 4294967295.0),
        Ty::I32 => (-2147483648.0, 2147483647.0),
        Ty::F32 => (f32::MIN as f64, f32::MAX as f64),
    };
    for (what, v) in [("initial", p.initial), ("safe", p.safe)] {
        if let Some(v) = v.filter(|v| !(lo..=hi).contains(v)) {
            return Err(format!(
                "block {}: point `{}`: {what} `{v}` is not a number from {lo} to {hi} (the range of its type)",
                b.id, p.name
            ));
        }
    }
    crate::hw::limit_of(p.min, p.max)
        .map_err(|e| format!("block {}: point `{}`: {e}", b.id, p.name))
}

/// A `modbus_device` point, checked.
fn point(b: &Block, p: &PointParam) -> Result<Point, String> {
    let err = |what: &str, v: &str, ok: &str| {
        Err(format!(
            "block {}: point `{}`: {what} `{v}` is not {ok}",
            b.id, p.name
        ))
    };
    if !super::is_id(&p.name) || p.name == "ok" || p.name == "age_ms" {
        return Err(format!(
            "block {}: point name `{}` must match [a-z][a-z0-9_]* and not be ok or age_ms",
            b.id, p.name
        ));
    }
    let o = |v: &Option<String>, d: &'static str| v.clone().unwrap_or_else(|| d.to_string());
    let table = o(&p.table, "holding");
    let Some(table) = parse_table(&table) else {
        return err("table", &table, "coil, discrete, holding or input");
    };
    let bits = matches!(table, Table::Coil | Table::Discrete);
    let ty = o(&p.ty, if bits { "bit" } else { "u16" });
    let Some(ty) = parse_ty(&ty) else {
        return err("type", &ty, "bit, u16, i16, u32, i32 or f32");
    };
    let dir = o(&p.dir, "in");
    let Some(dir) = parse_dir(&dir) else {
        return err("dir", &dir, "in or out");
    };
    let order = match o(&p.order, "big").as_str() {
        "big" => WordOrder::Big,
        "little" => WordOrder::Little,
        v => return err("order", v, "big or little"),
    };
    let limit = fits(b, p, ty)?;
    Ok(Point {
        name: p.name.clone(),
        table,
        address: p.address,
        ty,
        order,
        dir,
        initial: p.initial.unwrap_or(0.0),
        safe: p.safe.unwrap_or(0.0),
        limit,
    })
}

/// A whole-number param in `lo..=hi`, or `default` when it is absent.
fn whole(b: &Block, k: &str, default: u64, lo: u64, hi: u64) -> Result<u64, String> {
    match num(b, k) {
        None => Ok(default),
        Some(x) if x.fract() == 0.0 && (lo as f64..=hi as f64).contains(&x) => Ok(x as u64),
        Some(_) => Err(format!(
            "block {}: param `{k}` must be a whole number from {lo} to {hi}",
            b.id
        )),
    }
}

/// `fio4_dir`..`fio7_dir` of a `labjack_t4`.
fn fio_dirs(b: &Block) -> Result<Vec<PDir>, String> {
    (4..8)
        .map(|n| {
            let k = format!("fio{n}_dir");
            match text(b, &k) {
                None => Ok(PDir::In),
                Some(s) => parse_dir(s).ok_or_else(|| {
                    format!("block {}: param `{k}` is `{s}` (expected in | out)", b.id)
                }),
            }
        })
        .collect()
}

/// A `modbus_device`'s `points`, checked, and its `watchdog`.
fn listed(b: &Block) -> Result<(bool, Vec<Point>), String> {
    let Some(Param::Points(ps)) = b.params.get("points") else {
        return Err(format!(
            "block {}: param `points` must be a list of points",
            b.id
        ));
    };
    let mut pts: Vec<Point> = vec![];
    for p in ps {
        let new = point(b, p)?;
        if pts.iter().any(|q| q.name == new.name) {
            return Err(format!("block {}: duplicate point `{}`", b.id, new.name));
        }
        pts.push(new);
    }
    Ok((whole(b, "watchdog", 0, 0, 1)? == 1, pts))
}

fn endpoint(b: &Block) -> Result<String, String> {
    (text(b, "endpoint").filter(|e| !e.is_empty()))
        .map(str::to_string)
        .ok_or_else(|| format!("block {}: param `endpoint` must not be empty", b.id))
}

fn dev(b: &Block) -> Result<Dev, String> {
    let endpoint = endpoint(b)?;
    let (watchdog, points) = match b.ty.as_str() {
        "labjack_t4" => (false, t4_points(&fio_dirs(b)?)),
        "arduino_modbus" => (true, uno_points()),
        _ => listed(b)?,
    };
    Ok(Dev {
        endpoint,
        unit_id: whole(b, "unit_id", 1, 0, 255)? as u8,
        period_ms: whole(b, "period_ms", 20, 1, 60_000)?,
        watchdog,
        points,
    })
}

/// A `sel_ams` block, checked; `channels` are `(ch, scale, max)`. The model loader checks the values of `scale` and `max`.
struct SelAms {
    endpoint: String,
    baud: u32,
    channels: Vec<(u8, f64, f64)>,
}

fn channel(b: &Block, c: &ChannelParam) -> Result<(u8, f64, f64), String> {
    let ch =
        c.ch.filter(|n| n.fract() == 0.0 && (1.0..=12.0).contains(n))
            .ok_or_else(|| {
                let got = c.ch.map_or("missing".to_string(), |n| n.to_string());
                format!(
                    "block {}: channel `ch` must be a whole number from 1 to 12, not {got}",
                    b.id
                )
            })? as u8;
    let need = |v: Option<f64>, what: &str| {
        v.ok_or_else(|| format!("block {}: channel {ch} has no `{what}`", b.id))
    };
    Ok((ch, need(c.scale, "scale")?, need(c.max, "max")?))
}

fn sel_ams(b: &Block) -> Result<SelAms, String> {
    let Some(Param::Channels(cs)) = b.params.get("channels") else {
        return Err(format!(
            "block {}: param `channels` must be a list of channels",
            b.id
        ));
    };
    let mut channels: Vec<(u8, f64, f64)> = vec![];
    for c in cs {
        let new = channel(b, c)?;
        if channels.iter().any(|q| q.0 == new.0) {
            return Err(format!("block {}: channel {} is listed twice", b.id, new.0));
        }
        channels.push(new);
    }
    Ok(SelAms {
        endpoint: endpoint(b)?,
        baud: whole(b, "baud", 9600, 1, u32::MAX.into())? as u32,
        channels,
    })
}

pub(super) fn check(b: &Block) -> Result<(), String> {
    match b.ty.as_str() {
        "sel_ams" => sel_ams(b).map(drop),
        _ => dev(b).map(drop),
    }
}

/// Two Modbus blocks on one endpoint and unit id would fight over the device. Two `sel_ams` blocks on one port are refused when
/// the lowered model loads.
pub(super) fn check_all(d: &Diagram) -> Result<(), String> {
    let mut seen: Vec<(String, u8, &str)> = vec![];
    let modbus = |b: &&Block| is_hw(&b.ty) && b.ty != "sel_ams";
    for b in d.blocks.iter().filter(modbus) {
        let v = dev(b)?;
        // case and `localhost` are folded; other spellings of one address (a name and its IP) are not seen
        let host = v
            .endpoint
            .strip_prefix("tcp://")
            .unwrap_or(&v.endpoint)
            .to_lowercase();
        let host = match host.strip_prefix("localhost:") {
            Some(port) => format!("127.0.0.1:{port}"),
            None => host,
        };
        if let Some((_, _, other)) = seen.iter().find(|(e, u, _)| *e == host && *u == v.unit_id) {
            return Err(format!(
                "blocks {other} and {}: the same device (endpoint {host}, unit id {})",
                b.id, v.unit_id
            ));
        }
        seen.push((host, v.unit_id, &b.id));
    }
    Ok(())
}

/// The points of a block, by name and direction: none for a block that does not check.
fn named(b: &Block) -> Vec<(String, PDir)> {
    if b.ty != "sel_ams" {
        let points = dev(b).map(|d| d.points).unwrap_or_default();
        return points.into_iter().map(|p| (p.name, p.dir)).collect();
    }
    let channels = sel_ams(b).map(|a| a.channels).unwrap_or_default();
    (channels.iter())
        .flat_map(|c| ["mag", "ang", "freq"].map(|part| (format!("ch{}_{part}", c.0), PDir::Out)))
        .collect()
}

/// The ports of a hardware block: `ok`, `age_ms`, then one per point (an `in` point is an output port, an `out` point an
/// optional input port). A block that does not check has `ok` and `age_ms` only.
pub(super) fn ports(b: &Block) -> Vec<(String, Port)> {
    let sig = |name: &'static str, dir, optional| Port {
        name,
        dir,
        kind: PortKind::Signal,
        optional,
    };
    let mut v = vec![
        ("ok".to_string(), sig("ok", Dir::Out, false)),
        ("age_ms".to_string(), sig("age_ms", Dir::Out, false)),
    ];
    for (name, dir) in named(b) {
        let port = match dir {
            PDir::In => sig("point", Dir::Out, false),
            PDir::Out => sig("point", Dir::In, true),
        };
        v.push((name, port));
    }
    v
}

/// The entry of a Modbus block.
fn lower_modbus(b: &Block, drv: &HashMap<String, (String, String)>) -> Result<HwDef, String> {
    let v = dev(b)?;
    let mut points = vec![];
    for p in v.points {
        let expr = match p.dir {
            PDir::In => None,
            // an `out` point nothing drives is left out: the device keeps whatever it holds
            PDir::Out => match drv.get(&format!("{}.{}", b.id, p.name)) {
                Some((_, sym)) => Some(Src::S(sym.clone())),
                // so it is never written, `safe` included (docs/studio.md)
                None => continue,
            },
        };
        points.push((
            p.name,
            PointDef {
                table: Some(p.table),
                address: p.address,
                ty: Some(p.ty),
                order: Some(p.order),
                dir: Some(p.dir),
                initial: p.initial,
                safe: p.safe,
                min: p.limit.map(|l| l.0),
                max: p.limit.map(|l| l.1),
                expr,
            },
        ));
    }
    Ok(HwDef {
        name: b.id.clone(),
        endpoint: v.endpoint,
        unit_id: v.unit_id,
        period_ms: v.period_ms,
        timeout_ms: timeout_default(),
        watchdog: v.watchdog,
        reconnect_on_stop: true,
        points: Some(Ordered(points)),
        ams: None,
    })
}

/// The entry of a `sel_ams` block. An unwired input is a constant (0, 0 degrees, 60 Hz), so every channel is sent.
fn lower_ams(b: &Block, drv: &HashMap<String, (String, String)>) -> Result<HwDef, String> {
    let v = sel_ams(b)?;
    let channels = (v.channels.into_iter())
        .map(|(ch, scale, max)| {
            let wire = |part: &str| {
                let driven = drv.get(&format!("{}.ch{ch}_{part}", b.id));
                driven.map(|(_, sym)| Src::S(sym.clone()))
            };
            let def = ChannelDef {
                scale,
                max,
                mag: wire("mag").unwrap_or(Src::N(0.0)),
                ang: wire("ang"),
                freq: wire("freq"),
            };
            (ch.to_string(), def)
        })
        .collect();
    Ok(HwDef {
        name: b.id.clone(),
        endpoint: v.endpoint,
        unit_id: 1,
        period_ms: 20,
        timeout_ms: timeout_default(),
        watchdog: false,
        reconnect_on_stop: true,
        points: None,
        ams: Some(AmsDef {
            baud: v.baud,
            channels: Ordered(channels),
        }),
    })
}

pub(super) fn lower(
    d: &Diagram,
    drv: &HashMap<String, (String, String)>,
    doc: &mut Doc,
) -> Result<(), String> {
    for b in d.blocks.iter().filter(|b| is_hw(&b.ty)) {
        doc.hardware.push(match b.ty.as_str() {
            "sel_ams" => lower_ams(b, drv)?,
            _ => lower_modbus(b, drv)?,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn block(ty: &str, params: &[(&str, Param)]) -> Block {
        Block {
            id: "d".into(),
            ty: ty.into(),
            params: params
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect::<BTreeMap<_, _>>(),
            at: None,
            disabled: false,
            within: None,
        }
    }
    fn ep() -> (&'static str, Param) {
        ("endpoint", Param::Text("h:1".into()))
    }
    fn by_name(v: &[Point], n: &str) -> Point {
        v.iter().find(|p| p.name == n).unwrap().clone()
    }

    #[test]
    fn t4_map() {
        let b = block(
            "labjack_t4",
            &[ep(), ("fio6_dir", Param::Text("out".into()))],
        );
        let d = dev(&b).unwrap();
        assert!(!d.watchdog);
        assert_eq!((d.unit_id, d.period_ms), (1, 20));
        let at = |n: &str| {
            let p = by_name(&d.points, n);
            (p.table, p.address, p.ty, p.dir)
        };
        for (i, a) in [(0, 0), (1, 2), (2, 4), (3, 6)] {
            assert_eq!(
                at(&format!("ain{i}")),
                (Table::Holding, a, Ty::F32, PDir::In)
            );
        }
        assert_eq!(at("dac0"), (Table::Holding, 1000, Ty::F32, PDir::Out));
        assert_eq!(at("dac1"), (Table::Holding, 1002, Ty::F32, PDir::Out));
        for (n, dir) in [(4, PDir::In), (5, PDir::In), (6, PDir::Out), (7, PDir::In)] {
            assert_eq!(
                at(&format!("fio{n}")),
                (Table::Holding, 2000 + n, Ty::U16, dir)
            );
        }
        assert_eq!(d.points.len(), 10);
        assert!(d
            .points
            .iter()
            .all(|p| p.order == WordOrder::Big && p.initial == 0.0 && p.safe == 0.0));
    }

    #[test]
    fn uno_map() {
        let d = dev(&block(
            "arduino_modbus",
            &[ep(), ("period_ms", Param::Num(40.0))],
        ))
        .unwrap();
        assert!(d.watchdog);
        assert_eq!((d.unit_id, d.period_ms), (1, 40));
        let at = |n: &str| {
            let p = by_name(&d.points, n);
            (p.table, p.address, p.ty, p.dir)
        };
        for i in 0..4 {
            assert_eq!(
                at(&format!("a{i}")),
                (Table::Input, 2 * i, Ty::F32, PDir::In)
            );
        }
        assert_eq!(at("dac0"), (Table::Holding, 1000, Ty::F32, PDir::Out));
        for n in 2..6 {
            assert_eq!(
                at(&format!("d{n}")),
                (Table::Discrete, 2000 + n, Ty::Bit, PDir::In)
            );
        }
        for n in 6..10 {
            assert_eq!(
                at(&format!("d{n}")),
                (Table::Coil, 2000 + n, Ty::Bit, PDir::Out)
            );
        }
        assert_eq!(d.points.len(), 13);
    }

    #[test]
    fn ports_say_which_way_a_point_goes() {
        let ports = ports(&block(
            "labjack_t4",
            &[ep(), ("fio5_dir", Param::Text("out".into()))],
        ));
        let get = |n: &str| ports.iter().find(|(p, _)| p == n).unwrap().1;
        for n in ["ok", "age_ms", "ain0", "fio4", "fio6", "fio7"] {
            assert_eq!(get(n).dir, Dir::Out, "{n}");
            assert!(!get(n).optional);
        }
        for n in ["dac0", "dac1", "fio5"] {
            assert_eq!(get(n).dir, Dir::In, "{n}");
            assert!(get(n).optional);
        }
        assert_eq!(ports.len(), 12);
        // a block that does not check still has its two status ports
        let bad = ports_of_bad();
        assert_eq!(
            bad.iter().map(|p| p.0.as_str()).collect::<Vec<_>>(),
            ["ok", "age_ms"]
        );
    }
    fn ports_of_bad() -> Vec<(String, Port)> {
        ports(&block("labjack_t4", &[]))
    }

    #[test]
    fn two_spellings_of_one_endpoint_clash() {
        let dev = |id: &str, ep: &str| Block {
            id: id.into(),
            ..block("arduino_modbus", &[("endpoint", Param::Text(ep.into()))])
        };
        let d = |a: &str, b: &str| Diagram {
            subsystems: vec![],
            version: 2,
            dt: 0.02,
            substeps: None,
            time_scale: None,
            params: vec![],
            blocks: vec![dev("one", a), dev("two", b)],
            wires: vec![],
            publish: None,
            programs: Default::default(),
            devices: vec![],
        };
        assert!(check_all(&d("localhost:502", "127.0.0.1:502")).is_err());
        assert!(check_all(&d("LocalHost:502", "tcp://127.0.0.1:502")).is_err());
        assert!(check_all(&d("Host.X:1", "tcp://host.x:1")).is_err());
        assert!(check_all(&d("localhost:502", "127.0.0.1:503")).is_ok());
    }

    #[test]
    fn safe_and_initial_must_fit_the_type() {
        let q = |ty: &str, initial: Option<f64>, safe: Option<f64>| {
            let q = PointParam {
                name: "x".into(),
                address: 0,
                table: None,
                ty: Some(ty.into()),
                order: None,
                dir: None,
                initial,
                safe,
                min: None,
                max: None,
            };
            point(&block("modbus_device", &[]), &q)
        };
        assert!(q("u16", None, Some(-1.0)).unwrap_err().contains("safe"));
        assert!(q("u16", Some(65536.0), None)
            .unwrap_err()
            .contains("initial"));
        assert!(q("f32", Some(f64::NAN), None).is_err());
        assert!(q("f32", None, Some(f64::INFINITY)).is_err());
        assert!(q("i16", Some(-32769.0), None).is_err());
        assert!(q("i32", None, Some(2147483648.0)).is_err());
        assert!(q("u32", None, Some(-0.5)).is_err());
        assert!(q("bit", Some(2.0), None).is_err());
        for ok in [
            ("u16", 65535.0),
            ("i16", -32768.0),
            ("u32", 4294967295.0),
            ("i32", -2147483648.0),
            ("bit", 1.0),
            ("f32", 1.5),
        ] {
            assert!(q(ok.0, Some(ok.1), Some(ok.1)).is_ok(), "{ok:?}");
        }
    }

    #[test]
    fn presets_hold_their_dacs_to_the_rails_and_min_max_make_a_limit() {
        let lim = |ty: &str, n: &str| {
            let d = dev(&block(ty, &[ep()])).unwrap();
            by_name(&d.points, n).limit
        };
        assert_eq!(lim("labjack_t4", "dac0"), Some((0.0, 5.0)));
        assert_eq!(lim("labjack_t4", "dac1"), Some((0.0, 5.0)));
        assert_eq!(lim("labjack_t4", "ain0"), None);
        assert_eq!(lim("labjack_t4", "fio4"), None);
        assert_eq!(lim("arduino_modbus", "dac0"), Some((0.0, 3.3)));
        assert_eq!(lim("arduino_modbus", "a0"), None);
        let q = |min, max| {
            let q = PointParam {
                name: "x".into(),
                address: 0,
                table: None,
                ty: Some("f32".into()),
                order: None,
                dir: Some("out".into()),
                initial: None,
                safe: None,
                min,
                max,
            };
            point(&block("modbus_device", &[]), &q)
        };
        assert_eq!(q(None, None).unwrap().limit, None);
        assert_eq!(q(Some(1.0), Some(2.0)).unwrap().limit, Some((1.0, 2.0)));
        assert_eq!(
            q(None, Some(2.0)).unwrap().limit,
            Some((f64::NEG_INFINITY, 2.0))
        );
        let e = q(Some(3.0), Some(2.0)).unwrap_err();
        assert!(e.contains("`x`") && e.contains("min"), "{e}");
    }

    #[test]
    fn point_defaults() {
        let p = |t: Option<&str>, ty: Option<&str>| {
            let q = PointParam {
                name: "x".into(),
                address: 5,
                table: t.map(String::from),
                ty: ty.map(String::from),
                order: None,
                dir: None,
                initial: None,
                safe: None,
                min: None,
                max: None,
            };
            point(&block("modbus_device", &[]), &q).unwrap()
        };
        let d = p(None, None);
        assert_eq!(
            (d.table, d.ty, d.order, d.dir, d.address),
            (Table::Holding, Ty::U16, WordOrder::Big, PDir::In, 5)
        );
        assert_eq!(p(Some("coil"), None).ty, Ty::Bit);
        assert_eq!(p(Some("discrete"), None).ty, Ty::Bit);
        assert_eq!(p(Some("input"), None).ty, Ty::U16);
        assert_eq!(p(Some("input"), None).table, Table::Input);
        assert_eq!(p(None, Some("i16")).ty, Ty::I16);
        assert_eq!(p(None, Some("u32")).ty, Ty::U32);
        assert_eq!(p(None, Some("i32")).ty, Ty::I32);
        assert_eq!(p(None, Some("bit")).ty, Ty::Bit);
        assert_eq!(p(None, Some("f32")).ty, Ty::F32);
    }
}
