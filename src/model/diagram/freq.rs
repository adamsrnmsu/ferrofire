//! Lowering of the system frequency, governor and AGC blocks. Each is a state with an ODE on the v1 engine; the
//! frequency block reads every unit of the diagram (its `online`, set point and solved `p`).

use super::{num, num_text, power, signal, Block, Diagram, Doc, Drivers};
use crate::expr;
use crate::model::Kind;

pub(super) fn is_freq(ty: &str) -> bool {
    matches!(ty, "system_frequency" | "governor" | "agc")
}

pub(super) fn opt(b: &Block, k: &str, default: f64) -> String {
    match b.params.contains_key(k) {
        true => num_text(b, k),
        false => format!("({default:?})"),
    }
}

/// Block-specific parameter checks that need no other block.
pub(super) fn check(b: &Block) -> Result<(), String> {
    let bad = |p: &str, m: &str| Err(format!("block {}: param `{p}` {m}", b.id));
    let above_0 = |ps: &[&'static str]| {
        ps.iter()
            .find(|p| num(b, p).is_some_and(|v| v <= 0.0))
            .copied()
    };
    let positive = match b.ty.as_str() {
        "system_frequency" => above_0(&["f0", "base_mva"]),
        "governor" => above_0(&["r", "tg"]),
        _ => above_0(&["limit_mw"]),
    };
    if let Some(p) = positive {
        return bad(p, "must be greater than 0");
    }
    match (num(b, "p_min"), num(b, "p_max")) {
        (Some(lo), Some(hi)) if lo > hi => bad("p_min", "must not exceed `p_max`"),
        _ => Ok(()),
    }
}

pub(super) fn out(doc: &mut Doc, b: &Block, port: &str, e: String) {
    out_as(doc, b, port, Kind::Analog, e);
}

/// The output `block.port` of kind `ty`.
pub(super) fn out_as(doc: &mut Doc, b: &Block, port: &str, ty: Kind, e: String) {
    let name = format!("{}.{port}", b.id);
    doc.outputs.0.push((name, signal::out_def(ty, e)));
}

fn state_of(b: &Block) -> String {
    format!("{}.x", b.id)
}

fn input(b: &Block, drv: &Drivers, port: &str) -> Option<String> {
    drv.get(&format!("{}.{port}", b.id)).map(|d| d.1.clone())
}

/// The expression for the speed of island `island` (a number or expression): the first unit in block order that is
/// online with that island number, else 0.
pub(super) fn island_dw(d: &Diagram, sf: &Block, island: &str) -> String {
    d.blocks
        .iter()
        .filter(|g| power::is_unit(g))
        .rev()
        .fold("0".to_string(), |rest, g| {
            let (id, dw) = (&g.id, dw_state(sf, g));
            format!("(({id}.online && {id}.island == ({island})) ? {dw} : {rest})")
        })
}

pub(super) fn dw_state(sf: &Block, g: &Block) -> String {
    format!("{}.dw.{}", sf.id, g.id)
}

fn th_state(sf: &Block, g: &Block) -> String {
    format!("{}.th.{}", sf.id, g.id)
}

/// The inertia of a unit in seconds on the system base: a generator's `h_s`, or a forming inverter's `h_v` (which is
/// on its own `mbase`) times `mbase / base_mva`.
fn inertia(sf: &Block, g: &Block) -> f64 {
    match power::is_forming(g) {
        true => {
            let base = num(sf, "base_mva").unwrap_or(100.0);
            num(g, "h_v").unwrap_or(0.0) * num(g, "mbase").unwrap_or(0.0) / base
        }
        false => num(g, "h_s").unwrap_or(0.0),
    }
}

/// A unit's mechanical power: a generator's `p_set` (else `pg`), a forming inverter's droop state.
fn mechanical(g: &Block, drv: &Drivers) -> String {
    match power::is_forming(g) {
        true => format!("{}.pst", g.id),
        false => {
            input(g, drv, "p_set").unwrap_or_else(|| format!("({:?})", num(g, "pg").unwrap_or(0.0)))
        }
    }
}

/// One speed `dw` and one angle `th` per unit (generator or forming inverter). Units in one island (`same`) share `dw' = (P / base - d * dw) /
/// (2 H) + C / (H * TAU)`, `H`, `P` summed over the island's online units and `C = sum h_k * (dw_k - dw)` the
/// coupling that pulls units together after a close (0 while they agree); `th' = 360 * f0 * dw + A / (H * TAU)`.
/// A unit that is off follows the island its bus is in. With no inertia in the island both states decay to 0 with time constant `TAU`. The system block reports island 1.
fn frequency(d: &Diagram, b: &Block, drv: &Drivers, doc: &mut Doc) -> Result<(), String> {
    let devices = power::gen_devices(d)?;
    let tau = format!("({:?})", f64::max(0.1, 2.0 * d.dt));
    let (f0, base, damp) = (
        opt(b, "f0", 60.0),
        opt(b, "base_mva", 100.0),
        opt(b, "d", 1.0),
    );
    let gens: Vec<&Block> = d.blocks.iter().filter(|g| power::is_unit(g)).collect();
    let h_of = |g: &Block| inertia(b, g);
    for g in &gens {
        let (id, dw, th) = (&g.id, dw_state(b, g), th_state(b, g));
        out(doc, g, "isl_e", format!("({id}.online ? {id}.island : 0)"));
        out(
            doc,
            g,
            "isl_dp",
            format!("({}) - {id}.p", mechanical(g, drv)),
        );
        // the units in g's island: `isl_e` is a unit's island when it is online, else 0 (never equal to g's). A unit that
        // is off follows the island its bus is in (the one it would rejoin), so its return is continuous.
        let home = devices.get(&g.id).map_or(format!("{id}.island"), |(n, _)| {
            power::bus_tag(*n, "island")
        });
        let sum = |mode: u8, reference: &str, term: &dyn Fn(&Block) -> (f64, String)| {
            let units = gens.iter().map(|k| {
                let (w, v) = term(k);
                format!("{}.isl_e, {w:?}, {v}", k.id)
            });
            format!(
                "({home} > 0 ? {}({mode}, {home}, {reference}, {}) : 0)",
                expr::ISLAND_SUM,
                units.collect::<Vec<_>>().join(", ")
            )
        };
        let e = |k: &Block| format!("{}.isl_e", k.id);
        let h = sum(0, &e(g), &|k| (h_of(k), e(k)));
        let p = sum(1, &e(g), &|k| (0.0, format!("{}.isl_dp", k.id)));
        let c = sum(2, &dw, &|k| (h_of(k), dw_state(b, k)));
        let a = sum(2, &th, &|k| (h_of(k), th_state(b, k)));
        // the four island sums are outputs of the unit, so each is evaluated once per pass, not once per use
        for (n, e) in [("isl_h", h), ("isl_p", p), ("isl_c", c), ("isl_a", a)] {
            out(doc, g, n, e);
        }
        let (hh, pp, cc, aa) = (
            format!("{id}.isl_h"),
            format!("{id}.isl_p"),
            format!("{id}.isl_c"),
            format!("{id}.isl_a"),
        );
        let f = format!(
            "({hh} == 0 ? -{dw} / {tau} : (({pp}) / {base} - {damp} * {dw}) / (2 * {hh}) + {cc} / ({hh} * {tau}))"
        );
        signal::ode(doc, &dw, "0".into(), f);
        let f = format!("({hh} == 0 ? -{th} / {tau} : 360 * {f0} * {dw} + {aa} / ({hh} * {tau}))");
        signal::ode(doc, &th, "0".into(), f);
        // an inverter has its own `hz` (see `ibr`) and no `dw` port
        if g.ty == "generator" {
            out(doc, g, "dw", dw.clone());
            out(doc, g, "hz", format!("{f0} * (1 + {dw})"));
        }
    }
    let dw = island_dw(d, b, "1");
    let h = gens.iter().fold("0".to_string(), |h, g| {
        format!(
            "{h} + (({0}.online && {0}.island == 1) ? ({1:?}) : 0)",
            g.id,
            h_of(g)
        )
    });
    out(doc, b, "dw", dw.clone());
    out(doc, b, "hz", format!("{f0} * (1 + {dw})"));
    out(doc, b, "df_hz", format!("{f0} * {dw}"));
    out(doc, b, "h", h);
    Ok(())
}

/// The speed state of the generator that governor `b` drives, when `b.dw` is wired from the `system_frequency`'s `dw`.
fn own_dw(d: &Diagram, sf: Option<&Block>, b: &Block, drv: &Drivers) -> Option<String> {
    let sf = sf.filter(|sf| {
        drv.get(&format!("{}.dw", b.id))
            .is_some_and(|w| w.0 == format!("{}.dw", sf.id))
    })?;
    let pm = format!("{}.pm", b.id);
    let g = (d.blocks.iter()).find(|g| {
        g.ty == "generator"
            && drv
                .get(&format!("{}.p_set", g.id))
                .is_some_and(|w| w.1 == pm)
    })?;
    Some(dw_state(sf, g))
}

/// `pm' = (p_set + participation * agc - (rating / r) * dw - pm) / tg`, bounded, starting at `p_set`.
fn governor(d: &Diagram, sf: Option<&Block>, b: &Block, drv: &Drivers, doc: &mut Doc) {
    let x = state_of(b);
    let (dw, p_set) = (
        own_dw(d, sf, b, drv).or(input(b, drv, "dw")),
        input(b, drv, "p_set"),
    );
    let agc = input(b, drv, "agc").map_or("0".into(), |a| {
        format!("{} * ({a})", opt(b, "participation", 0.0))
    });
    let droop = format!(
        "({} / {}) * ({})",
        num_text(b, "rating_mw"),
        opt(b, "r", 0.05),
        dw.unwrap_or_default()
    );
    let p = p_set.unwrap_or_default();
    let f = format!("(({p}) + {agc} - {droop} - {x}) / {}", opt(b, "tg", 0.5));
    signal::ode(doc, &x, "0".into(), f);
    let s = doc.states.0.last_mut().expect("just pushed");
    (s.1.min, s.1.max) = (num(b, "p_min"), num(b, "p_max"));
    doc.seeds.push((x.clone(), format!("({p})")));
    out(doc, b, "pm", x);
}

/// `z' = -ki * bias * df_hz`, bounded by `limit_mw`.
fn agc(b: &Block, drv: &Drivers, doc: &mut Doc) {
    let x = state_of(b);
    let df = input(b, drv, "df_hz").unwrap_or_default();
    let f = format!(
        "-{} * ({} * ({df}))",
        opt(b, "ki", 0.1),
        num_text(b, "bias_mw_per_hz")
    );
    signal::ode(doc, &x, "0".into(), f);
    let lim = num(b, "limit_mw").expect("validated");
    let s = doc.states.0.last_mut().expect("just pushed");
    (s.1.min, s.1.max) = (Some(-lim), Some(lim));
    out(doc, b, "z", x);
}

/// The diagram's one `system_frequency`, if it has one.
pub(super) fn the_frequency(d: &Diagram) -> Result<Option<&Block>, String> {
    let mut seen: Option<&Block> = None;
    for b in d.blocks.iter().filter(|b| b.ty == "system_frequency") {
        if let Some(old) = seen.replace(b) {
            return Err(format!(
                "block {}: a diagram has one system_frequency, and {} is already one",
                b.id, old.id
            ));
        }
    }
    Ok(seen)
}

/// Each unit's angle state goes back to the power case; with no frequency block a unit's `dw` and `hz` are 0.
fn unit_angles(d: &Diagram, sf: Option<&Block>, doc: &mut Doc) -> Result<(), String> {
    let devices = power::gen_devices(d)?;
    for g in d.blocks.iter().filter(|g| power::is_unit(g)) {
        match sf {
            Some(sf) => doc
                .island_angles
                .push((devices[&g.id].1.clone(), th_state(sf, g))),
            None if g.ty == "generator" => {
                out(doc, g, "dw", "0".into());
                out(doc, g, "hz", "0".into());
            }
            None => {}
        }
    }
    Ok(())
}

pub(super) fn lower(d: &Diagram, drv: &Drivers, doc: &mut Doc) -> Result<(), String> {
    let sf = the_frequency(d)?;
    for b in d.blocks.iter().filter(|b| is_freq(&b.ty)) {
        match b.ty.as_str() {
            "system_frequency" => frequency(d, b, drv, doc)?,
            "governor" => governor(d, sf, b, drv, doc),
            _ => agc(b, drv, doc),
        }
    }
    unit_angles(d, sf, doc)
}
