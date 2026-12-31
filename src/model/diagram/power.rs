//! Lowering of the power blocks: every bus, line, transformer, generator and load of a diagram becomes one inline
//! case (`power:` of the lowered doc). A wired input becomes a `power.drive` entry on the bennu tag; each output
//! port is an expression over the bennu tags, so the lowered signal `block.port` reads like any other.
//! A `feeder` block is instead the whole network: it lowers onto `power.feeder` and has no ports.

use super::{
    end, freq, num, signal, text, Block, Diagram, Dir, Doc, Drivers, Param, PortKind, Wire,
};
use crate::model::{Kind, Ordered, PowerDef, Src};
use crate::power::case::{BusType, IBranch, IBus, IGen, Inline};
use crate::power::{Islands, Power};
use std::collections::HashMap;

const BASE_MVA: f64 = 100.0;
const DEG: f64 = std::f64::consts::PI / 180.0;

pub(super) fn is_power(ty: &str) -> bool {
    super::group(ty) == "power"
}

fn opt(b: &Block, k: &str, default: f64) -> f64 {
    num(b, k).unwrap_or(default)
}

/// Block-specific parameter checks that need no other block.
pub(super) fn check(b: &Block) -> Result<(), String> {
    let err = |m: String| Err(format!("block {}: {m}", b.id));
    match b.ty.as_str() {
        "bus" => {
            let n = opt(b, "number", 0.0);
            if n.fract() != 0.0 || n < 1.0 {
                return err("param `number` must be a whole number from 1".into());
            }
            match text(b, "type") {
                Some("slack" | "pv" | "pq") => Ok(()),
                o => err(format!(
                    "param `type` is `{}` (expected slack | pv | pq)",
                    o.unwrap_or("")
                )),
            }
        }
        "line" | "transformer" if opt(b, "r", 0.0).hypot(opt(b, "x", 0.0)) == 0.0 => {
            err("params `r` and `x` cannot both be 0".into())
        }
        "feeder" if !crate::bundle::plain_relative(text(b, "file").unwrap_or("")) => {
            err("param `file` must be a relative path inside the model's folder".into())
        }
        _ => Ok(()),
    }
}

/// The bus each terminal `block.port` of a device is wired to, from the diagram's electrical wires.
fn attachments(d: &Diagram) -> Result<HashMap<String, &Block>, String> {
    let mut at: HashMap<String, &Block> = HashMap::new();
    for w in d.wires.iter().filter(|w| elec(d, w)) {
        let err = |m: &str| Err(format!("wire {} -> {}: {m}", w.from, w.to));
        let (a, an, _) = end(d, w, &w.from, true)?;
        let (b, bn, _) = end(d, w, &w.to, false)?;
        let (bus, dev, port) = match (a.ty == "bus", b.ty == "bus") {
            (true, false) => (a, b, bn),
            (false, true) => (b, a, an),
            (true, true) => return err("joins two buses; wire a line or transformer between them"),
            _ => return err("joins two devices; wire each device terminal to a bus"),
        };
        if let Some(old) = at.insert(format!("{}.{port}", dev.id), bus) {
            return Err(format!(
                "block {}: terminal `{port}` is wired to both {} and {}",
                dev.id, old.id, bus.id
            ));
        }
    }
    Ok(at)
}

/// A wire between two electrical terminals.
fn elec(d: &Diagram, w: &Wire) -> bool {
    end(d, w, &w.from, true)
        .is_ok_and(|e| e.2.dir == Dir::Terminal && e.2.kind == PortKind::Electrical)
}

struct Net<'a> {
    d: &'a Diagram,
    at: HashMap<String, &'a Block>,
    numbers: HashMap<&'a str, i64>,
}

impl<'a> Net<'a> {
    /// The bus a terminal is wired to.
    fn bus(&self, b: &Block, port: &str) -> Result<&'a Block, String> {
        (self.at.get(&format!("{}.{port}", b.id)).copied())
            .ok_or_else(|| format!("block {}: terminal `{port}` is not connected", b.id))
    }
    fn number(&self, b: &Block, port: &str) -> Result<i64, String> {
        Ok(self.numbers[self.bus(b, port)?.id.as_str()])
    }
    fn blocks(&self, tys: &'static [&'static str]) -> impl Iterator<Item = &'a Block> {
        self.d
            .blocks
            .iter()
            .filter(move |b| tys.contains(&b.ty.as_str()))
    }
}

/// A grid-forming inverter (`mode: forming`).
pub(super) fn is_forming(b: &Block) -> bool {
    b.ty == "inverter" && text(b, "mode") == Some("forming")
}

/// A block that is a unit of its island: a generator, or a grid-forming inverter.
pub(super) fn is_unit(b: &Block) -> bool {
    b.ty == "generator" || is_forming(b)
}

/// Each grid-following inverter with the number of the bus it sits on; the bus must be a pq bus.
fn inverters<'a>(net: &Net<'a>) -> Result<Vec<(&'a Block, i64)>, String> {
    net.blocks(&["inverter"])
        .filter(|b| !is_forming(b))
        .map(|b| {
            let bus = net.bus(b, "t")?;
            match text(bus, "type") {
                Some("pq") | None => Ok((b, net.numbers[bus.id.as_str()])),
                Some(t) => Err(format!(
                    "block {}: terminal `t` is on {t} bus {}; an inverter needs a pq bus",
                    b.id, bus.id
                )),
            }
        })
        .collect()
}

/// Each grid-forming inverter with its bus number; the bus must hold a voltage, so it is a pv or slack bus.
fn formers<'a>(net: &Net<'a>) -> Result<Vec<(&'a Block, i64)>, String> {
    net.blocks(&["inverter"])
        .filter(|b| is_forming(b))
        .map(|b| {
            let bus = net.bus(b, "t")?;
            match text(bus, "type") {
                Some("pv" | "slack") => Ok((b, net.numbers[bus.id.as_str()])),
                _ => Err(format!(
                    "block {}: terminal `t` is on pq bus {}; a forming inverter needs a pv or slack bus",
                    b.id, bus.id
                )),
            }
        })
        .collect()
}

/// The bus number of every inverter block, by block id (empty with no inverter).
pub(super) fn inverter_buses(d: &Diagram) -> Result<HashMap<String, i64>, String> {
    if !d.blocks.iter().any(|b| b.ty == "inverter") {
        return Ok(HashMap::new());
    }
    let net = Net {
        d,
        at: attachments(d)?,
        numbers: numbers(d)?,
    };
    Ok((inverters(&net)?.into_iter())
        .chain(formers(&net)?)
        .map(|(b, n)| (b.id.clone(), n))
        .collect())
}

fn numbers(d: &Diagram) -> Result<HashMap<&str, i64>, String> {
    let mut seen: Vec<(i64, &str)> = vec![];
    for b in d.blocks.iter().filter(|b| b.ty == "bus") {
        let n = opt(b, "number", 0.0) as i64;
        if let Some((_, old)) = seen.iter().find(|s| s.0 == n) {
            return Err(format!(
                "block {}: bus number {n} is already used by block {old}",
                b.id
            ));
        }
        seen.push((n, &b.id));
    }
    Ok(seen.into_iter().map(|(n, id)| (id, n)).collect())
}

fn bus_row(b: &Block, load: Option<&Block>) -> IBus {
    let (pd, qd) = load.map_or((0.0, 0.0), |l| (opt(l, "p_mw", 0.0), opt(l, "q_mvar", 0.0)));
    IBus {
        id: opt(b, "number", 0.0),
        ty: BusType::S(text(b, "type").unwrap_or("pq").to_string()),
        vm: opt(b, "vm", 1.0),
        va: opt(b, "va", 0.0),
        pd,
        qd,
        gs: opt(b, "gs", 0.0),
        bs: opt(b, "bs", 0.0),
        base_kv: opt(b, "base_kv", 0.0),
        area: 1.0,
        zone: 1.0,
        vmax: opt(b, "vmax", 1.1),
        vmin: opt(b, "vmin", 0.9),
    }
}

fn branch_row(b: &Block, f: i64, t: i64) -> IBranch {
    IBranch {
        from: f as f64,
        to: t as f64,
        r: opt(b, "r", 0.0),
        x: opt(b, "x", 0.0),
        b: opt(b, "b", 0.0),
        rate: opt(b, "rate", 0.0),
        tap: opt(b, "tap", 0.0),
        shift: opt(b, "shift", 0.0),
        status: 1.0,
    }
}

fn gen_row(b: &Block, bus: i64) -> IGen {
    IGen {
        bus: bus as f64,
        pg: opt(b, "pg", 0.0),
        qg: opt(b, "qg", 0.0),
        vg: opt(b, "vg", 1.0),
        qmax: opt(b, "qmax", 0.0),
        qmin: opt(b, "qmin", 0.0),
        pmax: num(b, "pmax"),
        pmin: opt(b, "pmin", 0.0),
        status: 1.0,
        cost: match b.params.get("cost") {
            Some(Param::List(c)) => c.clone(),
            _ => vec![],
        },
    }
}

/// The case row of a grid-forming inverter: it holds `v_set`; `drive_formers` sets its `mw` and `active`.
fn former_row(b: &Block, bus: i64) -> IGen {
    let mbase = opt(b, "mbase", 0.0);
    IGen {
        bus: bus as f64,
        pg: 0.0,
        qg: 0.0,
        vg: opt(b, "v_set", 1.0),
        qmax: mbase,
        qmin: -mbase,
        pmax: Some(mbase),
        pmin: -mbase,
        status: 1.0,
        cost: vec![],
    }
}

/// The gen rows: every generator, then every forming inverter (so generator device names do not move).
fn gen_rows(net: &Net, dev: &mut Devices) -> Result<Vec<IGen>, String> {
    let mut units = vec![];
    for g in net.blocks(&["generator"]) {
        units.push((g, net.number(g, "t")?));
    }
    units.extend(formers(net)?);
    let mut count: HashMap<i64, usize> = HashMap::new();
    let row = |(b, n): (&Block, i64)| {
        let c = count.entry(n).and_modify(|c| *c += 1).or_insert(1);
        dev.gen
            .insert(b.id.clone(), (n, format!("generator-{c}_bus-{n}")));
        match b.ty.as_str() {
            "generator" => gen_row(b, n),
            _ => former_row(b, n),
        }
    };
    Ok(units.into_iter().map(row).collect())
}

/// Bennu device names of the case, by block id.
#[derive(Default)]
struct Devices {
    branch: HashMap<String, (i64, i64, String)>,
    gen: HashMap<String, (i64, String)>,
    load: HashMap<i64, String>,
}

/// One load per bus, as bennu has one `load-1_bus-N` device there.
fn loads<'a>(net: &Net<'a>) -> Result<HashMap<i64, &'a Block>, String> {
    let mut at: HashMap<i64, &Block> = HashMap::new();
    for l in net.blocks(&["load"]) {
        let n = net.number(l, "t")?;
        if let Some(old) = at.insert(n, l) {
            return Err(format!(
                "block {}: bus {n} already has load {}",
                l.id, old.id
            ));
        }
    }
    Ok(at)
}

fn case_of(net: &Net) -> Result<(Inline, Devices), String> {
    let ld = loads(net)?;
    let mut dev = Devices::default();
    let mut inline = Inline {
        base_mva: BASE_MVA,
        buses: vec![],
        branches: vec![],
        gens: vec![],
    };
    for b in net.blocks(&["bus"]) {
        let n = net.numbers[b.id.as_str()];
        inline.buses.push(bus_row(b, ld.get(&n).copied()));
    }
    let mut count: HashMap<(i64, i64), usize> = HashMap::new();
    for b in net.blocks(&["line", "transformer"]) {
        let (f, t) = (net.number(b, "a")?, net.number(b, "b")?);
        if f == t {
            return Err(format!(
                "block {}: both terminals are on the same bus ({f})",
                b.id
            ));
        }
        let c = count.entry((f, t)).and_modify(|c| *c += 1).or_insert(1);
        dev.branch
            .insert(b.id.clone(), (f, t, format!("branch-{c}_{f}-{t}")));
        inline.branches.push(branch_row(b, f, t));
    }
    inline.gens = gen_rows(net, &mut dev)?;
    dev.load = ld.iter().map(|(n, l)| (*n, l.id.clone())).collect();
    Ok((inline, dev))
}

/// A literal as expression text (parenthesised so a minus sign binds).
fn lit(x: f64) -> String {
    format!("({x:?})")
}

/// Real and reactive power into a branch at its `from` end, in MW and Mvar (MATPOWER's pi model).
// ponytail: built from the block's r, x, b, tap and shift as written, so a write to the matching tag changes the
// network but not these two outputs; read the tags directly if that matters.
fn flows(b: &Block, (vf, vt, af, at): (&str, &str, &str, &str)) -> (String, String) {
    let (r, x) = (opt(b, "r", 0.0), opt(b, "x", 0.0));
    let z2 = r * r + x * x;
    let (g, bs) = (r / z2, -x / z2);
    let tap = Some(opt(b, "tap", 0.0))
        .filter(|t| *t != 0.0)
        .unwrap_or(1.0);
    let phi = format!("(({af} - {at}) - {}) * {DEG:?}", lit(opt(b, "shift", 0.0)));
    let (g, bs, tap, half) = (lit(g), lit(bs), lit(tap), lit(opt(b, "b", 0.0) / 2.0));
    let mag = format!("{vf} * {vt} / {tap}");
    let p = format!(
        "{BASE_MVA:?} * ({vf} * {vf} * {g} / ({tap} * {tap}) - {mag} * ({g} * cos({phi}) + {bs} * sin({phi})))"
    );
    let q = format!(
        "{BASE_MVA:?} * (-{vf} * {vf} * ({bs} + {half}) / ({tap} * {tap}) - {mag} * ({g} * sin({phi}) - {bs} * cos({phi})))"
    );
    (p, q)
}

pub(super) fn bus_tag(n: i64, field: &str) -> String {
    format!("`bus-{n}`.{field}")
}

type Ports = Vec<(&'static str, String)>;

fn branch_outputs(d: &Diagram, b: &Block, dev: &Devices) -> Ports {
    let (f, t, name) = &dev.branch[&b.id];
    let on = format!("`{name}`.active");
    let (p, q) = flows(
        b,
        (
            &bus_tag(*f, "voltage"),
            &bus_tag(*t, "voltage"),
            &bus_tag(*f, "angle"),
            &bus_tag(*t, "angle"),
        ),
    );
    let live = format!(
        "{on} && {} > 0 && {} > 0",
        bus_tag(*f, "voltage"),
        bus_tag(*t, "voltage")
    );
    let mut ports = vec![
        ("p_from", format!("(({live}) ? {p} : 0)")),
        ("q_from", format!("(({live}) ? {q} : 0)")),
        ("active", on),
    ];
    ports.extend(sync_ports(d, b, &dev.branch[&b.id]));
    ports
}

/// `sync_angle` and `sync_slip_hz` of a branch (a breaker's is the branch it names), `close_angle` its latch. They
/// read what a sync-check relay does: nonzero only while the branch is open between two different energized islands.
/// `sync_raw` is the angle across the two islands whether or not the branch is open; it is the cached value of the
/// last full evaluation, which is what `latch` reads after a close.
fn sync_ports(d: &Diagram, b: &Block, (f, t, name): &(i64, i64, String)) -> Ports {
    if !can_split(d) {
        return ["sync_raw", "sync_angle", "sync_slip_hz", "close_angle"]
            .map(|p| (p, "0".to_string()))
            .into();
    }
    let (isl_f, isl_t) = (bus_tag(*f, "island"), bus_tag(*t, "island"));
    let apart = format!("{isl_f} > 0 && {isl_t} > 0 && {isl_f} != {isl_t}");
    let diff = format!("{} - {}", bus_tag(*f, "angle"), bus_tag(*t, "angle"));
    // wrapped to (-180, 180]: 180 - ((180 - a) mod 360)
    let wrap = format!("180 - ((180 - ({diff})) - 360 * floor((180 - ({diff})) / 360))");
    let slip = d
        .blocks
        .iter()
        .find(|s| s.ty == "system_frequency")
        .map_or("0".into(), |sf| {
            let dw = |i: &str| freq::island_dw(d, sf, i);
            format!(
                "{} * ({} - {})",
                freq::opt(sf, "f0", 60.0),
                dw(&isl_f),
                dw(&isl_t)
            )
        });
    let open = format!("`{name}`.active == 0");
    vec![
        ("sync_raw", format!("(({apart}) ? {wrap} : 0)")),
        ("sync_angle", format!("(({open}) ? {}.sync_raw : 0)", b.id)),
        (
            "sync_slip_hz",
            format!("(({open} && {apart}) ? {slip} : 0)"),
        ),
        ("close_angle", format!("{}.close_at", b.id)),
    ]
}

/// Only a diagram with two units can hold two energized islands; with fewer the sync ports are constant 0.
fn can_split(d: &Diagram) -> bool {
    d.blocks.iter().filter(|g| is_unit(g)).count() > 1
}

/// The `close_angle` latch of a branch-like block: the sync angle of the last evaluation before the branch closed.
/// The close reaches `active` and the solver before the step's resets run, but the output `sync_raw` is still what
/// the last evaluation left (the islands merge only in the next evaluation), so the reset reads exactly the last
/// published angle; in any other state `sync_raw` is 0 on a closed branch.
/// A close at exactly 0 or a multiple of 360 degrees (`sync_raw` == 0) is not latched: `close_angle` keeps the
/// previous close's angle. With real slip that angle is never hit exactly.
fn latch(d: &Diagram, b: &Block, dev: &Devices, doc: &mut Doc) {
    if !can_split(d) {
        return;
    }
    let Some((_, _, name)) = branch_of(b, dev) else {
        return;
    };
    let (raw, close) = (format!("{}.sync_raw", b.id), format!("{}.close_at", b.id));
    signal::ode(doc, &close, "0".into(), "0".into());
    doc.resets
        .push((close, format!("`{name}`.active != 0 && {raw} != 0"), raw));
}

/// The output ports of one power block as (port, expression).
fn outputs(b: &Block, net: &Net, dev: &Devices, drv: &Drivers) -> Result<Ports, String> {
    Ok(match b.ty.as_str() {
        "bus" => {
            let n = net.numbers[b.id.as_str()];
            vec![
                ("voltage", bus_tag(n, "voltage")),
                ("angle", bus_tag(n, "angle")),
            ]
        }
        "line" | "transformer" => branch_outputs(net.d, b, dev),
        "breaker" => {
            let br = breaker_branch(b, dev)?;
            let mut p = vec![("closed", format!("`{}`.active", br.2))];
            p.extend(sync_ports(net.d, b, br));
            p
        }
        "generator" => {
            let (n, name) = &dev.gen[&b.id];
            vec![
                ("p", format!("`{name}`.mw")),
                ("q", format!("`{name}`.mvar")),
                ("island", format!("`{name}`.island")),
                (
                    "online",
                    format!("`{name}`.active && {} > 0", bus_tag(*n, "voltage")),
                ),
            ]
        }
        _ => load_outputs(b, net, drv)?,
    })
}

/// What a load block alone asks of its bus: its wired `p` or `q`, else its `p_mw` or `q_mvar`.
fn load_base(b: &Block, drv: &Drivers, port: &str, param: &str) -> String {
    drv.get(&format!("{}.{port}", b.id))
        .map_or_else(|| lit(opt(b, param, 0.0)), |d| format!("({})", d.1))
}

fn load_outputs(b: &Block, net: &Net, drv: &Drivers) -> Result<Ports, String> {
    let n = net.number(b, "t")?;
    // inverters on the bus take part of the one bus load; the block still reads its own
    if inverters(net)?.iter().any(|i| i.1 == n) {
        return Ok(vec![
            ("p", load_base(b, drv, "p", "p_mw")),
            ("q", load_base(b, drv, "q", "q_mvar")),
        ]);
    }
    let name = format!("load-1_bus-{n}");
    let live = opt(b, "p_mw", 0.0) != 0.0 || opt(b, "q_mvar", 0.0) != 0.0;
    // a load of 0 with nothing wired has no bennu device, so nothing to read
    let rd = |port: &str, f: &str| match live || drv.contains_key(&format!("{}.{port}", b.id)) {
        true => format!("`{name}`.{f}"),
        false => "0".into(),
    };
    Ok(vec![("p", rd("p", "mw")), ("q", rd("q", "mvar"))])
}

/// The branch a line, transformer or breaker stands for.
fn branch_of<'a>(b: &Block, dev: &'a Devices) -> Option<&'a (i64, i64, String)> {
    match b.ty.as_str() {
        "line" | "transformer" => dev.branch.get(&b.id),
        "breaker" => breaker_branch(b, dev).ok(),
        _ => None,
    }
}

/// The branch a breaker's `on` names.
fn breaker_branch<'a>(b: &Block, dev: &'a Devices) -> Result<&'a (i64, i64, String), String> {
    let on = text(b, "on").unwrap_or("");
    dev.branch.get(on).ok_or_else(|| {
        format!(
            "block {}: param `on` is `{on}`, which is not a line or transformer",
            b.id
        )
    })
}

/// `power.drive` entries, one per tag; a second driver of the same tag is an error.
#[derive(Default)]
struct Drive(Vec<(String, Src)>, Vec<(String, String)>);

impl Drive {
    /// `wire` is the wire text (`from -> to`) kept so a write to the tag can be refused by name.
    fn put(&mut self, tag: String, sym: &str, wire: String, b: &Block) -> Result<(), String> {
        if self.0.iter().any(|o| o.0 == tag) {
            return Err(format!(
                "block {}: `{tag}` is already driven by another block",
                b.id
            ));
        }
        self.1
            .push((tag.clone(), format!("`{tag}` is driven by wire {wire}")));
        self.0.push((tag, Src::S(format!("({sym})"))));
        Ok(())
    }
}

fn drive_block(
    net: &Net,
    dev: &Devices,
    drv: &Drivers,
    b: &Block,
    out: &mut Drive,
) -> Result<(), String> {
    let mut put = |tag: String, port: &str| {
        let to = format!("{}.{port}", b.id);
        drv.get(&to).map_or(Ok(()), |d| {
            out.put(tag, &d.1, format!("{} -> {to}", d.0), b)
        })
    };
    match b.ty.as_str() {
        "breaker" => put(format!("{}.active", breaker_branch(b, dev)?.2), "closed"),
        // the slack's output is the solver's balance; its set point only reaches the frequency block
        "generator" if text(net.bus(b, "t")?, "type") == Some("slack") => Ok(()),
        "generator" => put(format!("{}.mw", dev.gen[&b.id].1), "p_set"),
        _ => {
            let n = net.number(b, "t")?;
            put(format!("load-1_bus-{n}.mw"), "p")?;
            put(format!("load-1_bus-{n}.mvar"), "q")
        }
    }
}

fn drives(net: &Net, dev: &Devices, drv: &Drivers) -> Result<Drive, String> {
    let mut out = Drive::default();
    let shared: Vec<i64> = inverters(net)?.iter().map(|i| i.1).collect();
    for b in net.blocks(&["breaker", "generator", "load"]) {
        // a bus with inverters is driven as a whole (`drive_inverters`)
        if b.ty == "load" && shared.contains(&net.number(b, "t")?) {
            continue;
        }
        drive_block(net, dev, drv, b, &mut out)?;
    }
    drive_inverters(net, drv, &mut out)?;
    drive_formers(net, dev, &mut out)?;
    Ok(out)
}

/// A forming inverter's unit is in service while `id.run`, and its set point is its mechanical power `id.pst`; the
/// first unit on a slack bus is the balance, so its `mw` is the solver's.
fn drive_formers(net: &Net, dev: &Devices, out: &mut Drive) -> Result<(), String> {
    for (b, n) in formers(net)? {
        let name = &dev.gen[&b.id].1;
        let mut put = |field: &str, port: &str| {
            let tag = format!("{name}.{field}");
            let wire = format!("{}.{port} -> {tag}", b.id);
            out.put(tag, &format!("{}.{port}", b.id), wire, b)
        };
        put("active", "run")?;
        let slack = text(net.bus(b, "t")?, "type") == Some("slack");
        if !(slack && *name == format!("generator-1_bus-{n}")) {
            put("mw", "pst")?;
        }
    }
    Ok(())
}

/// The one load of a bus with inverters is the bus's own load (its `load` block, else 0) less what the inverters
/// inject: bennu has one `load-1_bus-N` per bus, so an inverter is a negative share of it, not a row of its own.
fn drive_inverters(net: &Net, drv: &Drivers, out: &mut Drive) -> Result<(), String> {
    let invs = inverters(net)?;
    let mut buses: Vec<i64> = invs.iter().map(|i| i.1).collect();
    buses.sort_unstable();
    buses.dedup();
    let base = ld_of(net, &buses, drv)?;
    for n in buses {
        let here: Vec<&Block> = invs.iter().filter(|i| i.1 == n).map(|i| i.0).collect();
        for (field, port, base) in [("mw", "p", &base[&n].0), ("mvar", "q", &base[&n].1)] {
            let less: String = here.iter().map(|i| format!(" - {}.{port}", i.id)).collect();
            let wire = format!("{}.{port} -> bus {n} load", here[0].id);
            out.put(
                format!("load-1_bus-{n}.{field}"),
                &format!("{base}{less}"),
                wire,
                here[0],
            )?;
        }
    }
    Ok(())
}

/// For each bus in `buses`, the (p, q) its load block asks for.
fn ld_of(
    net: &Net,
    buses: &[i64],
    drv: &Drivers,
) -> Result<HashMap<i64, (String, String)>, String> {
    let mut at = HashMap::new();
    for l in net.blocks(&["load"]) {
        let n = net.number(l, "t")?;
        if buses.contains(&n) {
            at.insert(
                n,
                (
                    load_base(l, drv, "p", "p_mw"),
                    load_base(l, drv, "q", "q_mvar"),
                ),
            );
        }
    }
    for n in buses {
        at.entry(*n).or_insert_with(|| ("0".into(), "0".into()));
    }
    Ok(at)
}

/// The tag names a case publishes, in bennu order.
fn tag_names(inline: &Inline, drive: &[(String, Src)]) -> Result<Vec<String>, String> {
    let case = inline.to_case()?;
    let num = |p: &str, k: &str| {
        let dev = k.rsplit_once('.').map_or(k, |x| x.0);
        dev.strip_prefix(p).and_then(|n| n.parse::<i64>().ok())
    };
    let loads: Vec<i64> = drive
        .iter()
        .filter_map(|d| num("load-1_bus-", &d.0))
        .collect();
    let p = Power::new_with(case, Islands::Deenergize, (false, false), &loads, &[])
        .map_err(|e| format!("power: {e}"))?;
    Ok((0..p.n_tags()).map(|i| p.tag_name(i).to_string()).collect())
}

/// The device names of a diagram's case; none without a power block.
fn devices(d: &Diagram) -> Result<Devices, String> {
    if !d.blocks.iter().any(|b| is_power(&b.ty)) {
        return Ok(Devices::default());
    }
    let net = Net {
        d,
        at: attachments(d)?,
        numbers: numbers(d)?,
    };
    Ok(case_of(&net)?.1)
}

/// Bennu device name of every generator block, by block id.
pub(super) fn gen_devices(d: &Diagram) -> Result<HashMap<String, (i64, String)>, String> {
    Ok(devices(d)?.gen)
}

/// The block of every bennu device name.
pub(super) fn device_blocks(d: &Diagram) -> Result<HashMap<String, String>, String> {
    let dev = devices(d)?;
    let buses = numbers(d)?.into_iter();
    let buses = buses.map(|(id, n)| (format!("bus-{n}"), id.to_string()));
    let branches = dev.branch.into_iter().map(|(id, (_, _, name))| (name, id));
    let gens = dev.gen.into_iter().map(|(id, (_, name))| (name, id));
    let loads = dev.load.into_iter();
    let loads = loads.map(|(n, id)| (format!("load-1_bus-{n}"), id));
    Ok(buses.chain(branches).chain(gens).chain(loads).collect())
}

/// A feeder diagram holds one feeder block and no block of another power network. The file is read when the model
/// loads, so the tag names are known only there.
fn lower_feeder(d: &Diagram, f: &Block, doc: &mut Doc) -> Result<(), String> {
    let other = (d.blocks.iter()).find(|b| b.id != f.id && (is_power(&b.ty) || b.ty == "inverter"));
    if let Some(b) = other {
        return Err(format!(
            "block {}: a `{}` block cannot share a diagram with feeder block {}; the feeder file is the whole network",
            b.id, b.ty, f.id
        ));
    }
    doc.feeder_block = Some(f.id.clone());
    doc.power = Some(PowerDef {
        feeder: text(f, "file").map(String::from),
        vmin: num(f, "vmin"),
        vmax: num(f, "vmax"),
        max_interval: num(f, "max_interval"),
        ..PowerDef::default()
    });
    Ok(())
}

/// Lower every power block into `doc`; returns the power tags to publish after the Output-block tags (none named
/// for a feeder, whose tags follow by themselves).
pub(super) fn lower(d: &Diagram, drv: &Drivers, doc: &mut Doc) -> Result<Vec<String>, String> {
    match d.blocks.iter().find(|b| b.ty == "feeder") {
        Some(f) => lower_feeder(d, f, doc).map(|()| vec![]),
        None => lower_case(d, drv, doc),
    }
}

/// The balanced case of the bus, line, generator and load blocks.
fn lower_case(d: &Diagram, drv: &Drivers, doc: &mut Doc) -> Result<Vec<String>, String> {
    if !d.blocks.iter().any(|b| is_power(&b.ty)) {
        return Ok(vec![]);
    }
    let net = Net {
        d,
        at: attachments(d)?,
        numbers: numbers(d)?,
    };
    let (inline, dev) = case_of(&net)?;
    for b in d.blocks.iter().filter(|b| is_power(&b.ty)) {
        latch(d, b, &dev, doc);
        let ports = outputs(b, &net, &dev, drv)?;
        doc.outputs.0.extend(
            ports
                .into_iter()
                .map(|(port, e)| (format!("{}.{port}", b.id), signal::out_def(Kind::Analog, e))),
        );
    }
    let drive = drives(&net, &dev, drv)?;
    let tags = tag_names(&inline, &drive.0)?;
    doc.driven = drive.1;
    doc.power = Some(PowerDef {
        case: None,
        feeder: None,
        tags: Some("pypower".into()),
        resolve: None,
        max_interval: None,
        dc_fallback: false,
        enforce_q_lims: false,
        // with no unit left the grid is dead; it does not keep its last voltages
        islands: Some("blackout".into()),
        ramp: None,
        noise: None,
        drive: Ordered(drive.0),
        inline: Some(inline),
        vmin: None,
        vmax: None,
        short_circuit: None,
    });
    Ok(tags)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_device_name_leads_to_its_block() {
        let d = super::super::parse(
            "version: 2
dt: 0.1
blocks:
  - {id: west, type: bus, params: {number: 4, type: slack}}
  - {id: east, type: bus, params: {number: 9, type: pq}}
  - {id: l1, type: line, params: {r: 0.01, x: 0.1}}
  - {id: l2, type: line, params: {r: 0.01, x: 0.1}}
  - {id: g1, type: generator, params: {pg: 4, pmax: 100}}
  - {id: town, type: load, params: {p_mw: 4}}
wires:
  - {from: west.t, to: g1.t}
  - {from: west.t, to: l1.a}
  - {from: l1.b, to: east.t}
  - {from: west.t, to: l2.a}
  - {from: l2.b, to: east.t}
  - {from: east.t, to: town.t}
",
        )
        .unwrap();
        let of = device_blocks(&d).unwrap();
        let mut of: Vec<(&str, &str)> = of.iter().map(|(k, v)| (&**k, &**v)).collect();
        of.sort_unstable();
        assert_eq!(
            of,
            [
                ("branch-1_4-9", "l1"),
                ("branch-2_4-9", "l2"),
                ("bus-4", "west"),
                ("bus-9", "east"),
                ("generator-1_bus-4", "g1"),
                ("load-1_bus-9", "town"),
            ]
        );
        let none = super::super::parse(
            "version: 2\ndt: 0.1\nblocks: [{id: c, type: constant, params: {value: 1}}]\n",
        );
        assert_eq!(device_blocks(&none.unwrap()), Ok(HashMap::new()));
    }

    #[test]
    fn a_forming_inverter_row_is_rated_both_ways() {
        let b = Block {
            id: "x".into(),
            ty: "inverter".into(),
            params: [("mbase".to_string(), Param::Num(7.0))]
                .into_iter()
                .collect(),
            at: None,
            disabled: false,
            within: None,
        };
        let g = former_row(&b, 2);
        assert_eq!(
            (g.qmin, g.qmax, g.pmin, g.pmax),
            (-7.0, 7.0, -7.0, Some(7.0))
        );
    }
}
