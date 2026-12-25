//! The feeder file `tools/dss-export/export.py` writes (`"format": "ferrofire-feeder"`, `"version": 2`, and version 1
//! still loads, without ratings; fields in that directory's README), read and checked so nothing downstream indexes
//! out of range, and the assembly of its elements into the admittance matrix OpenDSS built.

use num_complex::Complex64 as C;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fmt::Display;
use std::path::Path;

pub const FORMAT: &str = "ferrofire-feeder";
pub const VERSION: u64 = 2;

#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Class {
    Line,
    Transformer,
    Capacitor,
    Reactor,
    Vsource,
}

/// One OpenDSS circuit element: `nodes` holds a node index per conductor, terminal-major, -1 for ground; `yprim` is its
/// primitive admittance, row-major `[re, im]`. A disabled element carries its Yprim but stamps nothing.
#[derive(Deserialize, Clone, Debug)]
pub struct Element {
    pub class: Class,
    pub name: String,
    pub switch: bool,
    pub enabled: bool,
    pub nodes: Vec<isize>,
    pub phase: Vec<u8>,
    pub yprim: Vec<[f64; 2]>,
    #[serde(rename = "static")]
    pub static_fields: BTreeMap<String, f64>,
    /// `NormAmps` and `EmergAmps` in amperes (0 is no rating): version 2, lines and transformers only.
    #[serde(default)]
    pub norm_amps: Option<f64>,
    #[serde(default)]
    pub emerg_amps: Option<f64>,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Bus {
    pub name: String,
    pub nodes: Vec<usize>,
    pub phases: Vec<u8>,
}

/// A load piece (a wye phase or a delta pair) between nodes `a` and `b` (-1 is ground); its share of the load's power.
#[derive(Deserialize, Clone, Debug)]
pub struct LoadPiece {
    pub load: String,
    pub piece: usize,
    pub a: isize,
    pub b: isize,
    pub kw: f64,
    pub kvar: f64,
    pub kv: f64,
    pub vminpu: f64,
    pub vmaxpu: f64,
    pub vlowpu: f64,
    pub model: i64,
}

/// The Norton current at the source's terminal-1 nodes.
#[derive(Deserialize, Clone, Debug)]
pub struct Source {
    pub nodes: Vec<usize>,
    pub inj: Vec<[f64; 2]>,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Regulator {
    pub transformer: String,
    pub winding: u8,
    pub tap: f64,
    pub min: f64,
    pub max: f64,
    pub step: f64,
    pub control: BTreeMap<String, String>,
}

/// A RegControl in time mode, on the regulator of the same transformer and winding. Voltages are on the `ptratio` base,
/// delays in seconds; `base_volts` is the winding's line-neutral rating.
#[derive(Deserialize, Clone, Debug)]
pub struct RegControl {
    pub transformer: String,
    pub winding: u8,
    pub vreg: f64,
    pub band: f64,
    pub ptratio: f64,
    pub ptphase: usize,
    pub base_volts: f64,
    pub delay: f64,
    pub tapdelay: f64,
    pub maxtapchange: i64,
}

/// A CapControl of type kvar: `element` (`line.x`) is monitored at `terminal`. With `volt_override` the voltage there
/// (on the `ptratio` base) closes under `vmin` and opens over `vmax`, ahead of the kvar settings.
#[derive(Deserialize, Clone, Debug)]
pub struct CapControl {
    pub capacitor: String,
    pub element: String,
    pub terminal: usize,
    pub on_kvar: f64,
    pub off_kvar: f64,
    pub volt_override: bool,
    pub vmin: f64,
    pub vmax: f64,
    pub ptratio: f64,
    pub ptphase: usize,
    pub delay: f64,
    pub delayoff: f64,
    pub deadtime: f64,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Reference {
    pub v: Vec<[f64; 2]>,
    pub tags: BTreeMap<String, f64>,
}

#[derive(Deserialize, Clone, Debug)]
pub struct FeederFile {
    pub format: String,
    pub version: u64,
    pub name: String,
    pub master: String,
    pub opendss: String,
    pub load_model1: bool,
    pub nodes: Vec<String>,
    pub node_kv: Vec<f64>,
    pub floating: Vec<usize>,
    pub buses: Vec<Bus>,
    pub elements: Vec<Element>,
    pub loads: Vec<LoadPiece>,
    pub source: Source,
    pub regulators: Vec<Regulator>,
    /// Optional: a file without these has no controls, and its taps and capacitors are the operator's.
    #[serde(default)]
    pub reg_controls: Vec<RegControl>,
    #[serde(default)]
    pub cap_controls: Vec<CapControl>,
    pub y: Vec<(usize, usize, f64, f64)>,
    pub reference: Reference,
}

#[derive(Deserialize)]
struct Head {
    format: String,
    version: u64,
}

/// Read and check a feeder file; every error names the file.
pub fn read(path: &Path) -> Result<FeederFile, String> {
    let err = |e: String| format!("feeder file {}: {e}", path.display());
    let bytes = std::fs::read(path).map_err(|e| err(e.to_string()))?;
    let head: Head = serde_json::from_slice(&bytes).map_err(|e| err(e.to_string()))?;
    if head.format != FORMAT || !(1..=VERSION).contains(&head.version) {
        let (f, v) = (head.format, head.version);
        return Err(err(format!(
            "format {f} version {v}, expected {FORMAT} version 1 or 2"
        )));
    }
    let f: FeederFile = serde_json::from_slice(&bytes).map_err(|e| err(e.to_string()))?;
    check(&f).map_err(err)?;
    Ok(f)
}

fn check(f: &FeederFile) -> Result<(), String> {
    let n = f.nodes.len();
    check_sizes(f, n)?;
    f.elements
        .iter()
        .try_for_each(|e| check_element(e, n, f.version))?;
    f.loads.iter().try_for_each(|l| check_load(l, n))?;
    check_y(&f.y, n)?;
    f.buses.iter().try_for_each(|b| check_bus(b, n))?;
    check_nodes("source", &f.source.nodes, n)?;
    f.regulators
        .iter()
        .try_for_each(|r| check_regulator(r, f))?;
    check_controls(f)?;
    check_nodes("floating", &f.floating, n)
}

fn check_controls(f: &FeederFile) -> Result<(), String> {
    f.reg_controls
        .iter()
        .try_for_each(|c| check_reg_control(c, f))?;
    f.cap_controls
        .iter()
        .try_for_each(|c| check_cap_control(c, f))
}

fn check_sizes(f: &FeederFile, n: usize) -> Result<(), String> {
    sized("node_kv", f.node_kv.len(), n)?;
    sized("reference v", f.reference.v.len(), n)?;
    sized("source inj", f.source.inj.len(), f.source.nodes.len())?;
    match f.node_kv.iter().find(|k| !(k.is_finite() && **k > 0.0)) {
        Some(k) => Err(format!("node_kv {k} is not a positive finite voltage base")),
        None => Ok(()),
    }
}

fn check_bus(b: &Bus, n: usize) -> Result<(), String> {
    let who = format!("bus {}", b.name);
    sized(&format!("{who}: phases"), b.phases.len(), b.nodes.len())?;
    check_nodes(&who, &b.nodes, n)
}

fn sized(what: &str, got: usize, want: usize) -> Result<(), String> {
    match got == want {
        true => Ok(()),
        false => Err(format!("{what} has {got} entries, expected {want}")),
    }
}

fn out_of_range(who: &str, i: impl Display, n: usize) -> String {
    format!("{who} node {i} out of range ({n} nodes)")
}

fn check_element(e: &Element, n: usize, version: u64) -> Result<(), String> {
    let who = format!("element {}", e.name);
    let rated = matches!(e.class, Class::Line | Class::Transformer);
    let good = |a: Option<f64>| a.is_some_and(|a| a.is_finite() && a >= 0.0);
    if version >= 2 && rated && !(good(e.norm_amps) && good(e.emerg_amps)) {
        return Err(format!(
            "{who}: version 2 needs norm_amps and emerg_amps, finite and 0 or more"
        ));
    }
    if let Some(i) = e.nodes.iter().find(|&&i| i < -1 || i >= n as isize) {
        return Err(out_of_range(&who, i, n));
    }
    sized(&format!("{who}: phase"), e.phase.len(), e.nodes.len())?;
    sized(
        &format!("{who}: yprim"),
        e.yprim.len(),
        e.nodes.len() * e.nodes.len(),
    )
}

fn check_load(l: &LoadPiece, n: usize) -> Result<(), String> {
    let who = format!("load {}:", l.load);
    if l.model != 1 {
        return Err(format!(
            "{who} OpenDSS load model {} is not supported (only model 1)",
            l.model
        ));
    }
    if !(l.kv.is_finite() && l.kv > 0.0 && l.kw.is_finite() && l.kvar.is_finite()) {
        return Err(format!(
            "{who} kw {}, kvar {}, kv {} must be finite with kv above 0",
            l.kw, l.kvar, l.kv
        ));
    }
    match [l.a, l.b].iter().find(|&&i| i < -1 || i >= n as isize) {
        Some(i) => Err(out_of_range(&who, i, n)),
        None => Ok(()),
    }
}

fn check_regulator(r: &Regulator, f: &FeederFile) -> Result<(), String> {
    let who = format!("regulator {}:", r.transformer);
    let t = f
        .elements
        .iter()
        .find(|e| e.name == r.transformer && e.class == Class::Transformer)
        .ok_or_else(|| format!("{who} no such transformer element"))?;
    let windings = t.static_fields.get("num_windings").copied().unwrap_or(0.0);
    match (1.0..=windings).contains(&f64::from(r.winding)) {
        true => Ok(()),
        false => Err(format!(
            "{who} winding {} out of range ({windings} windings)",
            r.winding
        )),
    }
}

/// Settings a timer can run on: finite, and not negative.
fn seconds(who: &str, t: &[f64]) -> Result<(), String> {
    match t.iter().all(|t| t.is_finite() && *t >= 0.0) {
        true => Ok(()),
        false => Err(format!("{who} delays must be finite and 0 or more")),
    }
}

fn check_reg_control(c: &RegControl, f: &FeederFile) -> Result<(), String> {
    let who = format!("reg_control {}:", c.transformer);
    let regulated = |r: &Regulator| r.transformer == c.transformer && r.winding == c.winding;
    if !f.regulators.iter().any(regulated) {
        return Err(format!("{who} no regulator on winding {}", c.winding));
    }
    let positive = [c.vreg, c.band, c.ptratio, c.base_volts];
    if !positive.iter().all(|x| x.is_finite() && *x > 0.0) {
        return Err(format!(
            "{who} vreg, band, ptratio and base_volts must be positive"
        ));
    }
    seconds(&who, &[c.delay, c.tapdelay])?;
    if c.maxtapchange < 0 {
        return Err(format!("{who} maxtapchange must be 0 or more"));
    }
    let e = enabled(
        f,
        &who,
        &c.transformer,
        find(f, Class::Transformer, &c.transformer),
    )?;
    check_phase(&who, f, e, usize::from(c.winding), c.ptphase)
}

fn check_cap_control(c: &CapControl, f: &FeederFile) -> Result<(), String> {
    let who = format!("cap_control {}:", c.capacitor);
    if !find(f, Class::Capacitor, &c.capacitor).is_some_and(|i| f.elements[i].enabled) {
        return Err(format!("{who} no enabled capacitor of that name"));
    }
    let settings = [c.on_kvar, c.off_kvar, c.vmin, c.vmax];
    if !settings.iter().all(|x| x.is_finite()) || !(c.ptratio.is_finite() && c.ptratio > 0.0) {
        return Err(format!(
            "{who} settings must be finite, with ptratio above 0"
        ));
    }
    seconds(&who, &[c.delay, c.delayoff, c.deadtime])?;
    let e = enabled(f, &who, &c.element, monitored(f, &c.element))?;
    check_phase(&who, f, e, c.terminal, c.ptphase)
}

/// The element of `class` called `name`: OpenDSS names are unique in a class only.
pub(super) fn find(f: &FeederFile, class: Class, name: &str) -> Option<usize> {
    (f.elements.iter()).position(|e| e.class == class && e.name == name)
}

/// The line or transformer a control's `element` (`line.x`, `transformer.x`) names.
pub(super) fn monitored(f: &FeederFile, element: &str) -> Option<usize> {
    let (class, name) = element.split_once('.')?;
    let class = match class {
        "line" => Class::Line,
        "transformer" => Class::Transformer,
        _ => return None,
    };
    find(f, class, name)
}

/// Terminals of an element: two, or a transformer's windings.
pub(super) fn terminals(f: &FeederFile, el: &Element) -> Result<usize, String> {
    if el.class != Class::Transformer {
        return Ok(2);
    }
    let n = el.static_fields.get("num_windings").ok_or_else(|| {
        format!(
            "feeder {}: transformer {} has no num_windings",
            f.name, el.name
        )
    })?;
    if *n < 1.0 {
        return Err(format!(
            "feeder {}: transformer {} has {n} windings, needs at least 1",
            f.name, el.name
        ));
    }
    Ok(*n as usize)
}

fn enabled<'a>(
    f: &'a FeederFile,
    who: &str,
    name: &str,
    e: Option<usize>,
) -> Result<&'a Element, String> {
    (e.map(|i| &f.elements[i]).filter(|e| e.enabled))
        .ok_or_else(|| format!("{who} no enabled line or transformer {name}"))
}

/// `e` has terminal (winding) `terminal`, and phase conductor `phase` on it.
fn check_phase(
    who: &str,
    f: &FeederFile,
    e: &Element,
    terminal: usize,
    phase: usize,
) -> Result<(), String> {
    let nterm = terminals(f, e)?;
    let conductors = e.nodes.len() / nterm;
    match (1..=nterm).contains(&terminal) && (1..=conductors).contains(&phase) {
        true => Ok(()),
        false => Err(format!(
            "{who} {} has no terminal {terminal}, phase {phase}",
            e.name
        )),
    }
}

fn check_y(y: &[(usize, usize, f64, f64)], n: usize) -> Result<(), String> {
    for (k, &(r, c, _, _)) in y.iter().enumerate() {
        for (what, i) in [("row", r), ("column", c)] {
            if i >= n {
                return Err(format!("y entry {k} {what} {i} out of range ({n} nodes)"));
            }
        }
    }
    Ok(())
}

fn check_nodes(who: &str, nodes: &[usize], n: usize) -> Result<(), String> {
    match nodes.iter().find(|&&i| i >= n) {
        Some(i) => Err(out_of_range(who, i, n)),
        None => Ok(()),
    }
}

/// OpenDSS load model 1 as a shunt: `Yeq = conj(S) / Vn^2` for the piece's share of the power at its voltage base.
pub(super) fn yeq(l: &LoadPiece) -> C {
    C::new(l.kw * 1e3, -l.kvar * 1e3) / (l.kv * 1e3).powi(2)
}

/// The admittance matrix OpenDSS built: every enabled element's Yprim plus every load piece's `Yeq`, ground rows dropped,
/// duplicates summed, entries that sum to exactly zero left out (OpenDSS stores none); row-major order.
pub fn assemble(f: &FeederFile) -> Vec<(usize, usize, C)> {
    let mut y: BTreeMap<(usize, usize), C> = BTreeMap::new();
    let mut add = |r: isize, c: isize, v: C| {
        if r >= 0 && c >= 0 {
            *y.entry((r as usize, c as usize)).or_default() += v;
        }
    };
    for e in f.elements.iter().filter(|e| e.enabled) {
        let n = e.nodes.len();
        for (k, p) in e.yprim.iter().enumerate() {
            add(e.nodes[k / n], e.nodes[k % n], C::new(p[0], p[1]));
        }
    }
    for l in &f.loads {
        let q = yeq(l);
        add(l.a, l.a, q);
        add(l.b, l.b, q);
        add(l.a, l.b, -q);
        add(l.b, l.a, -q);
    }
    let zero = C::new(0.0, 0.0);
    y.into_iter()
        .filter(|&(_, v)| v != zero)
        .map(|((r, c), v)| (r, c, v))
        .collect()
}
