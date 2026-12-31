//! Quasi-static AC power flow for model files (spec sections 3.4, 4). `Power` owns a case plus the PYPOWER tag
//! vocabulary (names and fields as pybennu's PyPower provider publishes them) and re-solves on demand.
//!
//! Deviations from pybennu, on purpose (spec decisions 8 and 9):
//! - load/shunt tags and bus `load_mw`/`shunt_mvar` writes do affect the solve (`load-1_bus-N.active=false` removes the load);
//! - a bus keeps its PV/PQ type when `active`/`slack` are written (pybennu turns every non-slack bus into PQ);
//! - `islands: deenergize` publishes VM = 0 for buses no reference generator can reach.

pub mod analyze;
pub mod case;
pub mod cpf;
pub mod feeder;
pub mod fixes;
pub mod lu;
pub mod mips;
pub mod opf;
pub mod pf;
pub mod ptdf;
pub mod sc;

use crate::model::Kind;
use case::*;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Islands {
    Fail,
    Deenergize,
    /// `Deenergize`, and the whole grid reads dead when no unit is left (every diagram).
    Blackout,
}

/// What a power model offers the engine: tags, writes, one solve a tick. Implemented by the balanced `Power` and by
/// `feeder::Feeder`; the engine holds one of them behind this trait.
pub trait Grid: Send {
    fn n_tags(&self) -> usize;
    fn tag_name(&self, i: usize) -> &str;
    fn tag_kind(&self, i: usize) -> Kind;
    fn tag_index(&self, name: &str) -> Option<usize>;
    fn writable(&self, i: usize) -> bool;
    /// Whether `x` may be written to tag `i`; the error is the refusal's message.
    fn check(&self, i: usize, x: f64) -> Result<(), String>;
    fn get(&self, i: usize) -> f64;
    fn set(&mut self, i: usize, x: f64);
    fn solve(&mut self);
    /// Advance by `dt`; true when the next tick must solve again.
    fn advance(&mut self, dt: f64) -> bool;
    fn converged(&self) -> bool;
    /// The `(min, max)` a write to tag `i` is judged by on the wire (none by default).
    fn limits(&self, _i: usize) -> (f64, f64) {
        (f64::NEG_INFINITY, f64::INFINITY)
    }
    /// Tags of the slack generators' `mw`, which the solver sets (none for a model without a swing generator concept).
    fn slack_mw_tags(&self) -> Vec<String> {
        vec![]
    }
    /// Internal island symbols (not published).
    fn island_symbols(&self) -> Vec<String> {
        vec![]
    }
    /// Island number behind `island_symbols()[i]`.
    fn island_value(&self, _i: usize) -> f64 {
        0.0
    }
    /// Index of the generator of device `dev`.
    fn gen_index(&self, _dev: &str) -> Option<usize> {
        None
    }
    /// Set generator `g`'s rotor angle in degrees; true when the bus angles moved.
    fn set_gen_angle(&mut self, _g: usize, _deg: f64) -> bool {
        false
    }
    /// Iterations the last `solve` took, for a solver that iterates.
    fn iterations(&self) -> Option<usize> {
        None
    }
    /// True when the grid runs regulator or capacitor controls: `ferrofire bench` then allows a longer p99.
    fn controlled(&self) -> bool {
        false
    }
    /// Time one refactor, one solve and one derive on the live state, for `ferrofire check`.
    fn cost(&mut self) -> Result<Option<Cost>, String> {
        Ok(None)
    }
    /// The solved state as a self-contained copy for `analyze`.
    fn snapshot(&self) -> Snap;
    /// The live snapshot and the snapshot with `writes` applied on a copy, or `None` when the grid takes no scenario (a feeder).
    fn scenario(&self, _writes: &[(usize, f64)]) -> Option<(Snapshot, Snapshot)> {
        None
    }
    /// A copy of a balanced grid for a fix search, or `None` for a feeder.
    fn balanced(&self) -> Option<Power> {
        None
    }
}

/// The solved state of either kind of grid, copied between two run ticks.
#[derive(Debug)]
pub enum Snap {
    Balanced(Snapshot),
    Feeder(feeder::FeederSnapshot),
}

/// A copy of a solved `Power` that an analysis can re-solve without touching the live model.
#[derive(Clone, Debug)]
pub struct Snapshot {
    /// `Power::effective()`: bus types and switched-off loads and shunts applied, warm VM and VA, and the scheduled PG of every generator
    /// (not the solved PG).
    pub case: Case,
    /// Device name of every generator row (`generator-1_bus-1`) and branch row (`branch-1_1-4`), as the tags use them.
    pub gen_dev: Vec<String>,
    pub branch_dev: Vec<String>,
    pub deenergize: bool,
    /// With no unit left every bus is dead, not a failed solve.
    pub blackout: bool,
    /// The grid has split at some point (`runpf_retry` then tries a flat start).
    pub split: bool,
    /// Bus row of the live reference island, kept as island 1 while it is energized.
    pub prefer: Option<usize>,
    /// The `power.short_circuit` overrides.
    pub sc: sc::Params,
}

/// `pf::runpf`, retried from a flat start when it fails on a grid that has split.
pub(crate) fn runpf_retry(eff: &Case, o: &pf::Opts, split: bool) -> Result<pf::Solved, String> {
    let r = pf::runpf(eff, o);
    if !split || o.dc || matches!(&r, Ok(s) if s.success) {
        return r;
    }
    // After islands split and merge the warm start can sit a long way from the network (a tie closed across a
    // large angle), where Newton diverges; a failed solve keeps the last solution, so it would diverge from the
    // same point every tick until a flat start is tried.
    // ponytail: only once split, so unsplit models publish exactly as before; drop `split` to try flat starts everywhere.
    let mut flat = eff.clone();
    flat.bus
        .iter_mut()
        .for_each(|b| (b[VM], b[VA]) = (1.0, 0.0));
    pf::runpf(&flat, o)
}

/// Seconds spent on one tick's parts of a feeder, as `Grid::cost` measures them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cost {
    pub refactor: f64,
    /// A whole `solve_step` that took `iterations` iterations.
    pub solve: f64,
    pub iterations: usize,
    pub derive: f64,
}

impl Cost {
    /// The worst tick: a refactor, a step of `ITER_CAP` iterations, a derive and the publish.
    pub fn worst(&self, publish: f64) -> f64 {
        self.refactor
            + feeder::ITER_CAP as f64 * self.solve / self.iterations as f64
            + self.derive
            + publish
    }
}

impl Grid for Power {
    fn slack_mw_tags(&self) -> Vec<String> {
        Power::slack_mw_tags(self)
    }
    fn island_symbols(&self) -> Vec<String> {
        Power::island_symbols(self)
    }
    fn island_value(&self, i: usize) -> f64 {
        Power::island_value(self, i)
    }
    fn gen_index(&self, dev: &str) -> Option<usize> {
        Power::gen_index(self, dev)
    }
    fn set_gen_angle(&mut self, g: usize, deg: f64) -> bool {
        Power::set_gen_angle(self, g, deg)
    }
    fn n_tags(&self) -> usize {
        Power::n_tags(self)
    }
    fn tag_name(&self, i: usize) -> &str {
        Power::tag_name(self, i)
    }
    fn tag_kind(&self, i: usize) -> Kind {
        Power::tag_kind(self, i)
    }
    fn tag_index(&self, name: &str) -> Option<usize> {
        Power::tag_index(self, name)
    }
    fn writable(&self, i: usize) -> bool {
        Power::writable(self, i)
    }
    fn check(&self, _i: usize, _x: f64) -> Result<(), String> {
        Ok(())
    }
    fn get(&self, i: usize) -> f64 {
        Power::get(self, i)
    }
    fn set(&mut self, i: usize, x: f64) {
        Power::set(self, i, x)
    }
    fn solve(&mut self) {
        Power::solve(self)
    }
    fn advance(&mut self, dt: f64) -> bool {
        Power::advance(self, dt)
    }
    fn converged(&self) -> bool {
        !self.alert
    }
    fn snapshot(&self) -> Snap {
        Snap::Balanced(Power::snapshot(self))
    }
    fn scenario(&self, writes: &[(usize, f64)]) -> Option<(Snapshot, Snapshot)> {
        Some(Power::scenario(self, writes))
    }
    fn balanced(&self) -> Option<Power> {
        Some(self.clone())
    }
}

/// Which case array a tag's row indexes.
#[derive(Clone, Copy, Debug)]
enum Tab {
    Bus,
    Gen,
    Branch,
}

/// Boolean fields: set from any nonzero, read back as 0/1.
#[derive(Clone, Copy, Debug)]
enum Flag {
    Alert,
    BusActive,
    BusSlack,
    LoadOn,
    ShuntOn,
    GenOn,    // gen status > 0
    BranchOn, // branch status != 0
}

/// How a tag reads and writes the case.
#[derive(Clone, Copy, Debug)]
enum F {
    /// One numeric column of its row.
    Cell(Tab, usize),
    /// Sum of a gen column over the generators on its bus (read-only).
    GenSum(usize),
    Flag(Flag),
    /// Bus BS while the shunt is in service, else 0 (writes go to BS).
    ShActual,
    /// Reads RATE_C, writes all three rating columns, as pybennu does.
    BrMva,
    /// Branch flow column (PF, QF, PT or QT) from the last good solve; 0 while the branch is out of service (read-only).
    /// A write to `active` reads 0 at once. bennu reads 0 at once too: its write runs a solve, and an out-of-service
    /// branch publishes 0 (fork test `test_out_of_service_branch_reads_zero_and_others_stay_live`).
    BrFlow(usize),
    /// Branch current in amps at the from end (`true`) or the to end: |S| / (sqrt(3) * V) with V = Vm * base kV of that
    /// bus; 0 while out of service or V is 0 (read-only). The to end is bennu's `current`.
    BrAmps(bool),
    /// Generator ramp tags (only present once `enable_ramp` ran), read-only.
    RampState,
    RampTarget,
}

/// Generator ramp (ww-1df.23.2). Per generator: `rate` MW/s (0 = instant, the PYPOWER behaviour), the `setpoint`
/// spin-up returns to, and the move in progress (`target`; `to_off` = status drops when PG reaches 0).
#[derive(Clone, Debug)]
struct Ramp {
    rate: Vec<f64>,
    setpoint: Vec<f64>,
    target: Vec<f64>,
    moving: Vec<bool>,
    to_off: Vec<bool>,
}

#[derive(Clone, Debug)]
struct Tag {
    name: String,
    kind: Kind,
    f: F,
    row: usize,
    writable: bool,
}

/// (field name, wire type, accessor, writable)
type Field = (&'static str, Kind, F, bool);

const AN: Kind = Kind::Analog;
const BI: Kind = Kind::Binary;
const fn bus(c: usize) -> F {
    F::Cell(Tab::Bus, c)
}
const fn gen(c: usize) -> F {
    F::Cell(Tab::Gen, c)
}
const fn br(c: usize) -> F {
    F::Cell(Tab::Branch, c)
}

const BUS_FIELDS: [Field; 10] = [
    ("voltage", AN, bus(VM), true),
    ("angle", AN, bus(VA), true),
    ("gen_mw", AN, F::GenSum(PG), false),
    ("gen_mvar", AN, F::GenSum(QG), false),
    ("load_mw", AN, bus(PD), true),
    ("load_mvar", AN, bus(QD), true),
    ("shunt_mvar", AN, bus(BS), true),
    ("base_kv", AN, bus(BASE_KV), true),
    ("active", BI, F::Flag(Flag::BusActive), true),
    ("slack", BI, F::Flag(Flag::BusSlack), true),
];
const LOAD_FIELDS: [Field; 4] = [
    ("bus", AN, bus(BUS_I), false),
    ("mw", AN, bus(PD), true),
    ("mvar", AN, bus(QD), true),
    ("active", BI, F::Flag(Flag::LoadOn), true),
];
const SHUNT_FIELDS: [Field; 4] = [
    ("bus", AN, bus(BUS_I), false),
    ("actual_mvar", AN, F::ShActual, true),
    ("nominal_mvar", AN, bus(BS), false),
    ("active", BI, F::Flag(Flag::ShuntOn), true),
];
const GEN_FIELDS: [Field; 8] = [
    ("mw", AN, gen(PG), true),
    ("mvar", AN, gen(QG), true),
    ("mw_max", AN, gen(PMAX), true),
    ("mw_min", AN, gen(PMIN), true),
    ("mvar_max", AN, gen(QMAX), true),
    ("mvar_min", AN, gen(QMIN), true),
    ("voltage", AN, gen(VG), true),
    ("active", BI, F::Flag(Flag::GenOn), true),
];
const BRANCH_FIELDS: [Field; 15] = [
    ("source", AN, br(F_BUS), false),
    ("target", AN, br(T_BUS), false),
    ("resistance", AN, br(BR_R), true),
    ("reactance", AN, br(BR_X), true),
    ("charging", AN, br(BR_B), true),
    ("mva_max", AN, F::BrMva, true),
    ("turns_ratio", AN, br(TAP), true),
    ("phase_angle", AN, br(SHIFT), true),
    ("active", BI, F::Flag(Flag::BranchOn), true),
    // pybennu's PyPower provider serves these from the solve (fork branch fix/pypower-branch-flows), read-only
    ("current_from", AN, F::BrAmps(true), false),
    ("current", AN, F::BrAmps(false), false),
    ("source_mw", AN, F::BrFlow(PF), false),
    ("source_mvar", AN, F::BrFlow(QF), false),
    ("target_mw", AN, F::BrFlow(PT), false),
    ("target_mvar", AN, F::BrFlow(QT), false),
];

#[derive(Clone)]
pub struct Power {
    pub case: Case,
    pub islands: Islands,
    pub dc_fallback: bool,
    /// PYPOWER's ENFORCE_Q_LIMS (off in sceptre's PyPower, hence off unless the model asks).
    pub enforce_q_lims: bool,
    pub alert: bool,
    /// The grid has split into islands at some point (see `solve`).
    split: bool,
    ramp: Option<Ramp>,
    gen_dev: Vec<String>,
    br_dev: Vec<String>,
    /// Behind an `Arc`, so a clone (a checkpoint a second, a fix search) copies the state and not the names.
    tags: Arc<Vec<Tag>>,
    by_name: Arc<HashMap<String, usize>>,
    bus_active: Vec<bool>,
    bus_slack: Vec<bool>,
    sc: sc::Params,
    pv_type: Vec<f64>, // type a non-slack bus takes: PV if it has a generator, else PQ (or the case's own PV/PQ)
    load_on: Vec<bool>,
    shunt_on: Vec<bool>,
    /// Island of every bus row and generator row after the last solve (0 dead, 1 the reference island).
    bus_isl: Vec<usize>,
    gen_isl: Vec<usize>,
    /// Bus row of every generator, and its angle offset in degrees (see `set_gen_angle`).
    gen_row: Vec<usize>,
    /// Each gen's scheduled PG (MW). The solve starts from it, and `case` shows the solved PG. Only a PG write, a ramp step or a spin-up
    /// moves it, and a gen the solve takes out (off, or on a dead bus) takes its solved 0. So a solve that moves the balancing PG
    /// onto a PV gen (a slack held at a Q limit, an island's local slack) does not change the start of the next solve.
    sched_pg: Vec<f64>,
    gen_angle: Vec<f64>,
    /// Bus row of each branch's from and to end (a missing bus reads row 0, never used: `pf` rejects
    /// a branch to an unknown bus, so no solve succeeds, `apply` does not run and the amps stay 0).
    br_ends: Vec<(usize, usize)>,
    /// Amps at the (from, to) end of each branch, worked out at each solve with its voltages, as bennu does.
    amps: Vec<(f64, f64)>,
}

fn f2(x: f64) -> bool {
    x != 0.0
}

fn bit(b: bool) -> f64 {
    b as u8 as f64
}

/// Bus number -> row.
fn bus_rows(case: &Case) -> HashMap<i64, usize> {
    (case.bus.iter().enumerate())
        .map(|(i, b)| (b[BUS_I] as i64, i))
        .collect()
}

/// A `power.drive` target must never be silently dropped: its bus has to exist.
fn check_extras(
    rows: &HashMap<i64, usize>,
    extra_loads: &[i64],
    extra_shunts: &[i64],
) -> Result<(), String> {
    for (what, l) in [("load", extra_loads), ("shunt", extra_shunts)] {
        if let Some(n) = l.iter().find(|n| !rows.contains_key(n)) {
            return Err(format!(
                "power.drive: {what}-1_bus-{n}: no bus {n} in the case"
            ));
        }
    }
    Ok(())
}

/// The type a non-slack bus takes: the case's own PV/PQ, else PV when it has a generator and PQ when not.
fn pv_types(case: &Case, rows: &HashMap<i64, usize>) -> Vec<f64> {
    let mut has_gen = vec![false; case.bus.len()];
    for r in case
        .gen
        .iter()
        .filter_map(|g| rows.get(&(g[GEN_BUS] as i64)))
    {
        has_gen[*r] = true;
    }
    (case.bus.iter().zip(has_gen))
        .map(|(b, g)| match b[BUS_TYPE] {
            t if t == PV || t == PQ => t,
            _ if g => PV,
            _ => PQ,
        })
        .collect()
}

/// The dense solver's memory limit: `Power::new_with` refuses a case needing more.
pub const DENSE_LIMIT_BYTES: u64 = 512 * 1024 * 1024;

/// What the dense solver holds for `nb` buses: the `nb` x `nb` complex admittance and the `2nb` x `2nb` real Jacobian.
pub fn dense_bytes(nb: usize) -> u64 {
    let n = nb as u64;
    16 * n * n + 8 * (2 * n) * (2 * n)
}

/// `Err` naming the size when `nb` buses would not fit in [`DENSE_LIMIT_BYTES`].
pub fn dense_guard(nb: usize) -> Result<(), String> {
    if dense_bytes(nb) > DENSE_LIMIT_BYTES {
        return Err(format!(
            "power: {nb} buses need about {:.1} GB in the dense solver (limit {:.1} GB)",
            dense_bytes(nb) as f64 / 1e9,
            DENSE_LIMIT_BYTES as f64 / 1e9
        ));
    }
    Ok(())
}

impl Power {
    /// `extra_loads` / `extra_shunts`: bus numbers that need a `load-1_bus-N` / `shunt-1_bus-N` device even though
    /// the case has none (a `power.drive` target must never be silently dropped).
    pub fn new(
        case: Case,
        islands: Islands,
        dc_fallback: bool,
        extra_loads: &[i64],
        extra_shunts: &[i64],
    ) -> Result<Power, String> {
        Self::new_with(
            case,
            islands,
            (dc_fallback, false),
            extra_loads,
            extra_shunts,
        )
    }

    /// `new` with the options as `(dc_fallback, enforce_q_lims)`.
    pub fn new_with(
        case: Case,
        islands: Islands,
        (dc_fallback, enforce_q_lims): (bool, bool),
        extra_loads: &[i64],
        extra_shunts: &[i64],
    ) -> Result<Power, String> {
        let nb = case.bus.len();
        dense_guard(nb)?;
        let rows = bus_rows(&case);
        check_extras(&rows, extra_loads, extra_shunts)?;
        let mut p = Power {
            islands,
            dc_fallback,
            enforce_q_lims,
            alert: false,
            split: false,
            ramp: None,
            gen_dev: vec![],
            br_dev: vec![],
            tags: Arc::default(),
            by_name: Arc::default(),
            bus_active: case.bus.iter().map(|b| b[BUS_TYPE] != NONE).collect(),
            bus_slack: case.bus.iter().map(|b| b[BUS_TYPE] == REF).collect(),
            sc: sc::Params::default(),
            pv_type: pv_types(&case, &rows),
            load_on: vec![true; nb],
            shunt_on: vec![true; nb],
            bus_isl: vec![0; nb],
            gen_isl: vec![0; case.gen.len()],
            gen_row: case
                .gen
                .iter()
                .map(|g| rows[&(g[GEN_BUS] as i64)])
                .collect(),
            gen_angle: vec![0.0; case.gen.len()],
            sched_pg: case.gen.iter().map(|g| g[PG]).collect(),
            amps: vec![(0.0, 0.0); case.branch.len()],
            br_ends: case
                .branch
                .iter()
                .map(|b| {
                    let row = |c: usize| rows.get(&(b[c] as i64)).copied().unwrap_or(0);
                    (row(F_BUS), row(T_BUS))
                })
                .collect(),
            case,
        };
        p.build_tags(extra_loads, extra_shunts);
        p.solve();
        Ok(p)
    }

    fn add(&mut self, name: String, kind: Kind, f: F, row: usize, writable: bool) {
        Arc::make_mut(&mut self.by_name).insert(name.clone(), self.tags.len());
        Arc::make_mut(&mut self.tags).push(Tag {
            name,
            kind,
            f,
            row,
            writable,
        });
    }

    fn add_device(&mut self, dev: &str, row: usize, fields: &[Field]) {
        for &(fld, kind, f, writable) in fields {
            self.add(format!("{dev}.{fld}"), kind, f, row, writable);
        }
    }

    /// Same device/field order as pybennu's `elements` dict (bus incl. bus-alert, load, shunt, gen, branch).
    fn build_tags(&mut self, extra_loads: &[i64], extra_shunts: &[i64]) {
        self.add(
            "bus-alert.active".into(),
            BI,
            F::Flag(Flag::Alert),
            0,
            false,
        );
        for i in 0..self.case.bus.len() {
            let dev = format!("bus-{}", self.case.bus[i][BUS_I] as i64);
            self.add_device(&dev, i, &BUS_FIELDS);
        }
        let has_load = |b: &BusRow| b[PD] != 0.0 || b[QD] != 0.0;
        self.add_bus_devices("load", extra_loads, &LOAD_FIELDS, has_load);
        self.add_bus_devices("shunt", extra_shunts, &SHUNT_FIELDS, |b| b[BS] != 0.0);
        self.add_gens();
        self.add_branches();
    }

    /// `load-1_bus-N` / `shunt-1_bus-N`: on buses that carry one (or were asked for).
    fn add_bus_devices(
        &mut self,
        kind: &str,
        extra: &[i64],
        fields: &[Field],
        present: impl Fn(&BusRow) -> bool,
    ) {
        for i in 0..self.case.bus.len() {
            let b = self.case.bus[i];
            let id = b[BUS_I] as i64;
            if present(&b) || extra.contains(&id) {
                self.add_device(&format!("{kind}-1_bus-{id}"), i, fields);
            }
        }
    }

    /// The `mw` tag of each slack bus's first unit: the solver sets it (its output is the power-flow balance).
    pub fn slack_mw_tags(&self) -> Vec<String> {
        let rows = bus_rows(&self.case);
        (self.gen_dev.iter().zip(&self.case.gen))
            .filter(|(d, g)| {
                let bus = g[GEN_BUS] as i64;
                **d == gen_dev_name(1, bus) && self.bus_slack[rows[&bus]]
            })
            .map(|(d, _)| format!("{d}.mw"))
            .collect()
    }

    fn add_gens(&mut self) {
        let mut cnt: HashMap<i64, usize> = HashMap::new();
        for r in 0..self.case.gen.len() {
            let bus = self.case.gen[r][GEN_BUS] as i64;
            let c = cnt.entry(bus).or_insert(0);
            *c += 1;
            let dev = gen_dev_name(*c, bus);
            self.add_device(&dev, r, &GEN_FIELDS);
            self.gen_dev.push(dev);
        }
    }

    /// Turn the generator ramp on: `global` MW/s for every generator, `per_gen` (device name, MW/s) overriding it;
    /// a generator with no rate (or 0) keeps the instant PYPOWER behaviour. Adds `ramp_state` (0 idle, 1 rising,
    /// 2 falling) and `ramp_target` (MW) to every generator. PG of a PV generator is the ramp's; the slack's PG
    /// is the solver's balance, so ramp PV generators.
    pub fn enable_ramp(
        &mut self,
        global: Option<f64>,
        per_gen: &[(String, f64)],
    ) -> Result<(), String> {
        if self.ramp.is_some() {
            return Err("ramp: already enabled".into());
        }
        let ok = |x: f64| x.is_finite() && x >= 0.0;
        if !global.is_none_or(ok) || !per_gen.iter().all(|g| ok(g.1)) {
            return Err("ramp: rate must be a finite MW/s >= 0".into());
        }
        let mut rate = vec![global.unwrap_or(0.0); self.gen_dev.len()];
        for (name, x) in per_gen {
            let r = (self.gen_dev.iter().position(|d| d == name))
                .ok_or(format!("ramp: no generator {name}"))?;
            rate[r] = *x;
        }
        let sp = self.sched_pg.clone();
        let n = sp.len();
        self.ramp = Some(Ramp {
            rate,
            target: sp.clone(),
            setpoint: sp,
            moving: vec![false; n],
            to_off: vec![false; n],
        });
        for r in 0..n {
            let dev = self.gen_dev[r].clone();
            self.add(format!("{dev}.ramp_state"), AN, F::RampState, r, false);
            self.add(format!("{dev}.ramp_target"), AN, F::RampTarget, r, false);
        }
        Ok(())
    }

    fn ramps(&self, r: usize) -> bool {
        self.ramp.as_ref().is_some_and(|rp| rp.rate[r] > 0.0)
    }

    /// A status command on a ramped generator: spin-up turns status on and rises from the current PG (0 when it was
    /// off) to the setpoint; spin-down falls to 0, then drops status. Mid-ramp commands retarget from the current PG.
    fn ramp_status(&mut self, r: usize, on: bool) {
        let was_on = self.case.gen[r][GEN_STATUS] > 0.0;
        let pg = self.sched_pg[r];
        let Some(rp) = self.ramp.as_mut() else { return };
        if on && !was_on {
            self.case.gen[r][GEN_STATUS] = 1.0;
            self.case.gen[r][PG] = 0.0;
            self.sched_pg[r] = 0.0;
        } else if !on && was_on && pg <= 0.0 {
            self.case.gen[r][GEN_STATUS] = 0.0;
        }
        if on {
            rp.target[r] = rp.setpoint[r];
            rp.to_off[r] = false;
            rp.moving[r] = self.sched_pg[r] != rp.setpoint[r];
        } else if was_on && pg > 0.0 {
            rp.target[r] = 0.0;
            rp.to_off[r] = true;
            rp.moving[r] = true;
        }
    }

    /// Status and PG writes on a ramped generator are commands, not assignments. True when handled.
    fn ramp_write(&mut self, f: F, r: usize, x: f64) -> bool {
        match f {
            F::Flag(Flag::GenOn) if self.ramps(r) => self.ramp_status(r, f2(x)),
            F::Cell(Tab::Gen, PG) if self.ramps(r) => self.ramp_setpoint(r, x),
            _ => return false,
        }
        true
    }

    /// A PG write on a ramped generator is its new setpoint; a running generator ramps to it (unless it is
    /// spinning down, which keeps the setpoint for the next spin-up).
    fn ramp_setpoint(&mut self, r: usize, x: f64) {
        let live = self.case.gen[r][GEN_STATUS] > 0.0;
        let pg = self.sched_pg[r];
        let Some(rp) = self.ramp.as_mut() else { return };
        rp.setpoint[r] = x;
        if live && !rp.to_off[r] {
            rp.target[r] = x;
            rp.moving[r] = pg != x;
        }
    }

    /// Move every ramping generator `rate * dt` toward its target. True when anything moved (re-solve).
    pub fn advance(&mut self, dt: f64) -> bool {
        let Some(rp) = self.ramp.as_mut() else {
            return false;
        };
        let mut moved = false;
        for r in 0..rp.rate.len() {
            if !rp.moving[r] {
                continue;
            }
            moved = true;
            let g = &mut self.case.gen[r];
            let step = rp.rate[r] * dt;
            let sched = &mut self.sched_pg[r];
            *sched += (rp.target[r] - *sched).clamp(-step, step);
            g[PG] = *sched;
            if *sched == rp.target[r] {
                rp.moving[r] = false;
                if std::mem::take(&mut rp.to_off[r]) {
                    g[GEN_STATUS] = 0.0;
                }
            }
        }
        moved
    }

    fn ramp_get(&self, f: F, r: usize) -> f64 {
        let Some(rp) = self.ramp.as_ref() else {
            return 0.0;
        };
        match f {
            F::RampTarget => rp.target[r],
            _ if !rp.moving[r] => 0.0,
            _ if rp.target[r] > self.sched_pg[r] => 1.0,
            _ => 2.0,
        }
    }

    fn add_branches(&mut self) {
        let mut cnt: HashMap<(i64, i64), usize> = HashMap::new();
        for r in 0..self.case.branch.len() {
            let (f, t) = (
                self.case.branch[r][F_BUS] as i64,
                self.case.branch[r][T_BUS] as i64,
            );
            let c = cnt.entry((f, t)).or_insert(0);
            *c += 1;
            let dev = format!("branch-{}_{}-{}", c, f, t);
            self.add_device(&dev, r, &BRANCH_FIELDS);
            self.br_dev.push(dev);
        }
    }

    /// The model's internal island symbols, never published: `bus-N.island` per bus row, then `<gen device>.island`.
    pub fn island_symbols(&self) -> Vec<String> {
        let buses = self
            .case
            .bus
            .iter()
            .map(|b| format!("bus-{}.island", b[BUS_I] as i64));
        buses
            .chain(self.gen_dev.iter().map(|d| format!("{d}.island")))
            .collect()
    }

    /// Island number behind `island_symbols()[i]`.
    pub fn island_value(&self, i: usize) -> f64 {
        let nb = self.bus_isl.len();
        (if i < nb {
            self.bus_isl[i]
        } else {
            self.gen_isl[i - nb]
        }) as f64
    }

    /// About what a clone takes: the case arrays are nearly all of it.
    pub fn bytes(&self) -> usize {
        let c = &self.case;
        size_of::<Power>()
            + size_of_val(&c.bus[..])
            + size_of_val(&c.gen[..])
            + size_of_val(&c.branch[..])
    }

    pub fn n_tags(&self) -> usize {
        self.tags.len()
    }
    pub fn tag_name(&self, i: usize) -> &str {
        &self.tags[i].name
    }
    pub fn tag_kind(&self, i: usize) -> Kind {
        self.tags[i].kind
    }
    pub fn tag_index(&self, name: &str) -> Option<usize> {
        self.by_name.get(name).copied()
    }
    pub fn writable(&self, i: usize) -> bool {
        self.tags[i].writable
    }

    fn bus_gen_sum(&self, row: usize, col: usize) -> f64 {
        let id = self.case.bus[row][BUS_I];
        self.case
            .gen
            .iter()
            .filter(|g| g[GEN_BUS] == id)
            .map(|g| g[col])
            .sum()
    }

    fn cell(&self, tab: Tab, r: usize, col: usize) -> f64 {
        match tab {
            Tab::Bus => self.case.bus[r][col],
            Tab::Gen => self.case.gen[r][col],
            Tab::Branch => self.case.branch[r][col],
        }
    }

    fn cell_mut(&mut self, tab: Tab, r: usize, col: usize) -> &mut f64 {
        match tab {
            Tab::Bus => &mut self.case.bus[r][col],
            Tab::Gen => &mut self.case.gen[r][col],
            Tab::Branch => &mut self.case.branch[r][col],
        }
    }

    fn flag(&self, fl: Flag, r: usize) -> bool {
        match fl {
            Flag::Alert => self.alert,
            Flag::BusActive => self.bus_active[r],
            Flag::BusSlack => self.bus_slack[r],
            Flag::LoadOn => self.load_on[r],
            Flag::ShuntOn => self.shunt_on[r],
            Flag::GenOn => self.case.gen[r][GEN_STATUS] > 0.0,
            Flag::BranchOn => self.case.branch[r][BR_STATUS] != 0.0,
        }
    }

    fn set_flag(&mut self, fl: Flag, r: usize, x: f64) {
        match fl {
            Flag::Alert => {}
            Flag::BusActive => self.bus_active[r] = f2(x),
            Flag::BusSlack => self.bus_slack[r] = f2(x),
            Flag::LoadOn => self.load_on[r] = f2(x),
            Flag::ShuntOn => self.shunt_on[r] = f2(x),
            Flag::GenOn => self.case.gen[r][GEN_STATUS] = bit(f2(x)),
            Flag::BranchOn => self.case.branch[r][BR_STATUS] = bit(f2(x)),
        }
    }

    pub fn get(&self, i: usize) -> f64 {
        let t = &self.tags[i];
        let r = t.row;
        match t.f {
            F::Cell(tab, col) => self.cell(tab, r, col),
            F::GenSum(col) => self.bus_gen_sum(r, col),
            F::Flag(fl) => bit(self.flag(fl, r)),
            F::ShActual if self.shunt_on[r] => self.case.bus[r][BS],
            F::ShActual => 0.0,
            F::BrMva => self.case.branch[r][RATE_C],
            F::BrFlow(_) | F::BrAmps(_) => self.br_get(t.f, r),
            F::RampState | F::RampTarget => self.ramp_get(t.f, r),
        }
    }

    fn br_get(&self, f: F, r: usize) -> f64 {
        match f {
            F::BrFlow(col) => self.br_flow(r, col),
            F::BrAmps(from) => self.br_amps(r, from),
            _ => 0.0,
        }
    }

    fn br_flow(&self, r: usize, col: usize) -> f64 {
        if self.flag(Flag::BranchOn, r) {
            self.case.branch[r][col]
        } else {
            0.0
        }
    }

    /// Amps at one end from the last solve; 0 while the branch is out of service.
    fn br_amps(&self, r: usize, from: bool) -> f64 {
        let (f, t) = self.amps[r];
        match (self.flag(Flag::BranchOn, r), from) {
            (false, _) => 0.0,
            (_, true) => f,
            (_, false) => t,
        }
    }

    /// |S| / (sqrt(3) V) in amps for S in MVA (`p`, `q`) at a bus: V is its Vm times its base kV, and 0 V gives 0 A.
    fn amps_at(&self, bus: usize, p: f64, q: f64) -> f64 {
        let kv = self.case.bus[bus][VM] * self.case.bus[bus][BASE_KV];
        if kv > 0.0 {
            1000.0 * p.hypot(q) / (3f64.sqrt() * kv)
        } else {
            0.0
        }
    }

    /// Work the amps of every branch out of the flows and bus voltages of the solve that was just applied.
    fn set_amps(&mut self) {
        self.amps = (0..self.amps.len())
            .map(|r| {
                let (f, t) = self.br_ends[r];
                let b = &self.case.branch[r];
                (self.amps_at(f, b[PF], b[QF]), self.amps_at(t, b[PT], b[QT]))
            })
            .collect();
    }

    /// A cell write; a PG write is also the new schedule.
    fn set_cell(&mut self, tab: Tab, r: usize, col: usize, x: f64) {
        *self.cell_mut(tab, r, col) = x;
        if matches!((tab, col), (Tab::Gen, PG)) {
            self.sched_pg[r] = x;
        }
    }

    /// Edit the case. Read-only tags are ignored. Binary fields take any nonzero as true.
    pub fn set(&mut self, i: usize, x: f64) {
        let (f, r, writable) = (self.tags[i].f, self.tags[i].row, self.tags[i].writable);
        if !writable || self.ramp_write(f, r, x) {
            return;
        }
        match f {
            F::Cell(tab, col) => self.set_cell(tab, r, col, x),
            F::Flag(fl) => self.set_flag(fl, r, x),
            F::ShActual => self.case.bus[r][BS] = x,
            F::BrMva => {
                for col in RATE_A..=RATE_C {
                    self.case.branch[r][col] = x;
                }
            } // pybennu writes all three rating columns
            F::GenSum(_) | F::BrFlow(_) | F::BrAmps(_) | F::RampState | F::RampTarget => {}
        }
    }

    /// The case as the solver sees it: bus types from active/slack, de-activated loads and shunts zeroed.
    fn effective(&self) -> Case {
        let mut c = self.case.clone();
        for (g, row) in c.gen.iter_mut().enumerate() {
            row[PG] = self.sched_pg[g];
        }
        let shift = self.angle_shifts();
        for (i, b) in c.bus.iter_mut().enumerate() {
            if shift[self.bus_isl[i]] != 0.0 {
                b[VA] -= shift[self.bus_isl[i]];
            }
            b[BUS_TYPE] = if !self.bus_active[i] {
                NONE
            } else if self.bus_slack[i] {
                REF
            } else {
                self.pv_type[i]
            };
            if !self.load_on[i] {
                b[PD] = 0.0;
                b[QD] = 0.0;
            }
            if !self.shunt_on[i] {
                b[BS] = 0.0;
            }
        }
        c
    }

    /// Island of bus `row` (0 dead, 1 the reference island) as of the last solve.
    pub fn bus_island(&self, row: usize) -> usize {
        self.bus_isl[row]
    }

    /// Island of generator `g` (0 when it is out of service or its bus is dead).
    pub fn gen_island(&self, g: usize) -> usize {
        self.gen_isl[g]
    }

    /// Index of the generator with bennu device name `dev`.
    pub fn gen_index(&self, dev: &str) -> Option<usize> {
        self.gen_dev.iter().position(|d| d == dev)
    }

    /// Number of energized islands.
    pub fn n_islands(&self) -> usize {
        self.bus_isl.iter().copied().max().unwrap_or(0)
    }

    /// The lowest-row generator of island `k`.
    fn island_unit(&self, k: usize) -> Option<usize> {
        self.gen_isl.iter().position(|&i| i == k)
    }

    /// Angle offset of every island number (index 0 dead): island k's lowest-row generator angle less island 1's.
    /// The reference island and a dead one are never shifted.
    fn angle_shifts(&self) -> Vec<f64> {
        let off = |k| self.island_unit(k).map_or(0.0, |g| self.gen_angle[g]);
        (0..=self.n_islands())
            .map(|k| if k < 2 { 0.0 } else { off(k) - off(1) })
            .collect()
    }

    /// Set the angle of generator `g` (degrees): every bus of the other islands that rides on it moves with it at once.
    /// Returns whether any bus angle moved (never when the grid is not split).
    pub fn set_gen_angle(&mut self, g: usize, deg: f64) -> bool {
        // only an island's lowest-row unit moves buses (see `angle_shifts`), and none does on an unsplit grid
        if self.island_unit(self.gen_isl[g]) != Some(g) || self.n_islands() < 2 {
            self.gen_angle[g] = deg;
            return false;
        }
        let before = self.angle_shifts();
        self.gen_angle[g] = deg;
        let after = self.angle_shifts();
        let mut moved = false;
        for (b, &k) in self.case.bus.iter_mut().zip(&self.bus_isl) {
            if after[k] != before[k] {
                b[VA] += after[k] - before[k];
                moved = true;
            }
        }
        moved
    }

    fn apply(&mut self, s: &pf::Solved) {
        self.bus_isl.clone_from(&s.island);
        self.split |= self.n_islands() > 1;
        for g in 0..self.gen_isl.len() {
            let live = self.case.gen[g][GEN_STATUS] > 0.0;
            self.gen_isl[g] = if live {
                self.bus_isl[self.gen_row[g]]
            } else {
                0
            };
        }
        // a gen the solve takes out (off, or on a dead bus) is read back at 0 MW and stays there (pybennu parity); every other gen
        // keeps its schedule; the solve moves only the case PG it reports (e.g. the balancing PG of a slack held at a Q limit)
        for g in 0..self.sched_pg.len() {
            if self.gen_isl[g] == 0 {
                self.sched_pg[g] = s.case.gen[g][PG];
            }
        }
        let shift = self.angle_shifts();
        let s = &s.case;
        for ((b, r), &k) in self.case.bus.iter_mut().zip(&s.bus).zip(&self.bus_isl) {
            b[VM] = r[VM];
            b[VA] = if shift[k] == 0.0 {
                r[VA]
            } else {
                r[VA] + shift[k]
            };
        }
        for (g, r) in self.case.gen.iter_mut().zip(&s.gen) {
            g[PG] = r[PG];
            g[QG] = r[QG];
        }
        for (b, r) in self.case.branch.iter_mut().zip(&s.branch) {
            b[PF] = r[PF];
            b[QF] = r[QF];
            b[PT] = r[PT];
            b[QT] = r[QT];
        }
        self.set_amps();
    }

    /// The state an analysis solves again: see `Snapshot`.
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            case: self.effective(),
            gen_dev: self.gen_dev.clone(),
            branch_dev: self.br_dev.clone(),
            deenergize: self.deenergize(),
            blackout: self.islands == Islands::Blackout,
            split: self.split,
            prefer: self.prefer(),
            sc: self.sc.clone(),
        }
    }

    /// Keep the `power.short_circuit` overrides, each checked against the case: a device must exist, a line takes
    /// `r0 x0 b0`, a transformer `sn_mva vector_group`.
    pub fn set_short_circuit(
        &mut self,
        grid: sc::GridSc,
        gens: &[(String, sc::GenSc)],
        branches: &[(String, sc::BranchSc)],
    ) -> Result<(), String> {
        grid.check()?;
        let mut p = sc::Params {
            grid,
            gens: vec![Default::default(); self.gen_dev.len()],
            branches: vec![Default::default(); self.br_dev.len()],
        };
        for (name, g) in gens {
            g.check(name)?;
            let r = self.gen_dev.iter().position(|d| d == name);
            p.gens[r.ok_or(format!("power.short_circuit: no generator {name}"))?] = g.clone();
        }
        for (name, b) in branches {
            let r = (self.br_dev.iter().position(|d| d == name))
                .ok_or(format!("power.short_circuit: no branch {name}"))?;
            b.check(
                name,
                sc::is_transformer(&self.case, r),
                &self.case.branch[r],
            )?;
            p.branches[r] = b.clone();
        }
        self.sc = p;
        Ok(())
    }

    /// The live snapshot, and the snapshot of a copy with `writes` set at their end value (no ramp). Both de-energize islands, as N-1 does.
    pub fn scenario(&self, writes: &[(usize, f64)]) -> (Snapshot, Snapshot) {
        // ponytail: clones the tag table too, on the run thread; share it behind an Arc if a scenario shows in the overrun count
        let mut copy = self.clone();
        copy.ramp = None;
        for &(i, x) in writes {
            copy.set(i, x);
        }
        let mut snaps = (self.snapshot(), copy.snapshot());
        snaps.0.deenergize = true;
        snaps.1.deenergize = true;
        snaps
    }

    fn deenergize(&self) -> bool {
        self.islands != Islands::Fail
    }

    /// Once split, the reference island stays island 1 (its first bus row) as the load moves.
    fn prefer(&self) -> Option<usize> {
        (self.n_islands() > 1)
            .then(|| self.bus_isl.iter().position(|&k| k == 1))
            .flatten()
    }

    /// Solve from the stored (warm) voltages. On failure keep the last good results, raise `bus-alert`
    /// (publishing the DC solution instead when `dc_fallback`).
    pub fn solve(&mut self) {
        let eff = self.effective();
        let o = pf::Opts {
            deenergize: self.deenergize(),
            blackout: self.islands == Islands::Blackout,
            enforce_q_lims: self.enforce_q_lims,
            prefer: self.prefer(),
            ..Default::default()
        };
        let r = runpf_retry(&eff, &o, self.split);
        let why = match r {
            Ok(s) if s.success => {
                self.apply(&s);
                self.alert = false;
                return;
            }
            Ok(_) => "did not converge".to_string(),
            Err(e) => e,
        };
        if !self.alert {
            tracing::warn!(
                "power flow failed ({why}); keeping the last solution, bus-alert raised"
            );
        }
        self.alert = true;
        if self.dc_fallback {
            if let Ok(s) = pf::runpf(&eff, &pf::Opts { dc: true, ..o }) {
                self.apply(&s);
                for g in self.case.gen.iter_mut() {
                    g[QG] = 0.0;
                }
                // a DC result has no volts and no vars: amps from it would only look real
                self.amps.fill((0.0, 0.0));
            }
        }
    }
}

/// Device name of the `n`th (1-based) generator on `bus`; `slack_mw_tags` matches the first unit by it.
fn gen_dev_name(n: usize, bus: i64) -> String {
    format!("generator-{n}_bus-{bus}")
}
