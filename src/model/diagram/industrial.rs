//! Lowering of the `industrial` blocks, the field-device layer between a controller and the process: each device
//! publishes a writable `<id>.fault` tag whose named modes an operator, a PLC or a probe can set.

use super::fluid::driver;
use super::freq::{opt, out, out_as};
use super::signal::{follow, ode, INSTANT};
use super::{num, num_text, signal, text, Block, Doc, Drivers};
use crate::hint::did_you_mean;
use crate::model::{Default_, InputDef, Kind, LineDef, Src};

/// Fault modes of a sensor, in wire order (the index is the tag's value). `no_reading` is a sensor that is off or taken
/// out for repair: the input it feeds reads the low end of the range, and the tag says that this is not a reading.
const SENSOR_MODES: [&str; 6] = [
    "ok",
    "stuck",
    "fail_high",
    "fail_low",
    "drift",
    "no_reading",
];
/// Fault modes of an actuator, in wire order.
const ACTUATOR_MODES: [&str; 4] = ["ok", "stuck", "fail_min", "fail_max"];
/// Fault modes of a belt, in wire order.
const BELT_MODES: [&str; 4] = ["ok", "jam", "slip", "overload"];
/// The `noise` words of a sensor.
const NOISE: [&str; 3] = ["none", "jitter", "gaussian"];

pub(super) fn is_industrial(ty: &str) -> bool {
    super::group(ty) == "industrial"
}

/// Block-specific parameter checks, after the generic ones.
pub(super) fn check(b: &Block) -> Result<(), String> {
    match b.ty.as_str() {
        "belt" => check_belt(b),
        "motor" => check_motor(b),
        "actuator" => check_range(b, (0.0, 1.0)),
        _ => check_range(b, (f64::NAN, f64::NAN)),
    }
}

/// A sensor's or actuator's `min < max` (an actuator's range defaults to 0..1), then the rest of its own checks.
fn check_range(b: &Block, default: (f64, f64)) -> Result<(), String> {
    let bad = |m: &str| Err(format!("block {}: {m}", b.id));
    let (lo, hi) = (
        num(b, "min").or(Some(default.0)),
        num(b, "max").or(Some(default.1)),
    );
    if let (Some(lo), Some(hi)) = (lo, hi) {
        if lo >= hi {
            return bad("params `min` and `max` need min < max");
        }
    }
    if b.ty == "actuator" {
        return check_actuator(b, lo, hi);
    }
    check_sensor(b)
}

/// A sensor's `noise` word and `amplitude`.
fn check_sensor(b: &Block) -> Result<(), String> {
    let bad = |m: &str| Err(format!("block {}: {m}", b.id));
    let noise = text(b, "noise").unwrap_or("none");
    if !NOISE.contains(&noise) {
        let hint = did_you_mean(noise, NOISE);
        return bad(&format!(
            "param `noise` is `{noise}` (expected none | jitter | gaussian){hint}"
        ));
    }
    if noise == "none" && b.params.contains_key("amplitude") {
        return bad("param `amplitude` has no effect with noise `none`; set `noise` to jitter or gaussian, or remove it");
    }
    signal::positive(b)
}

/// A motor's speed limits, trip voltage and efficiency; its ramp times are positive.
fn check_motor(b: &Block) -> Result<(), String> {
    let bad = |m: &str| Err(format!("block {}: {m}", b.id));
    let (lo, hi) = (
        num(b, "min_speed").unwrap_or(0.0),
        num(b, "max_speed").unwrap_or(1.0),
    );
    if lo < 0.0 || lo > hi {
        return bad("params `min_speed` and `max_speed` need 0 <= min_speed <= max_speed");
    }
    if num(b, "v_min").is_some_and(|v| v < 0.0) {
        return bad("param `v_min` must not be negative");
    }
    if num(b, "eta").is_some_and(|e| e <= 0.0 || e > 1.0) {
        return bad("param `eta` must be within (0, 1]");
    }
    signal::positive(b)
}

/// A belt's `max_items` is a whole number of items the line can hold; the lengths and times are positive.
fn check_belt(b: &Block) -> Result<(), String> {
    // lowering reads these as numbers: an expression would panic (length) or silently fall back to the default
    for p in ["length", "pitch", "eye_window"] {
        if b.params.contains_key(p) && num(b, p).is_none() {
            return Err(format!(
                "block {}: param `{p}` must be a number, not an expression",
                b.id
            ));
        }
    }
    if num(b, "slip").is_some_and(|s| !(0.0..=1.0).contains(&s)) {
        return Err(format!("block {}: param `slip` must be from 0 to 1", b.id));
    }
    match num(b, "max_items") {
        Some(n) if n.fract() != 0.0 || !(1.0..=4096.0).contains(&n) => Err(format!(
            "block {}: param `max_items` is {n} (expected a whole number from 1 to 4096)",
            b.id
        )),
        _ => signal::positive(b),
    }
}

/// An actuator's `deadband` and `init`, against its (defaulted) range.
fn check_actuator(b: &Block, lo: Option<f64>, hi: Option<f64>) -> Result<(), String> {
    let bad = |m: &str| Err(format!("block {}: {m}", b.id));
    let (lo, hi) = (lo.unwrap_or(0.0), hi.unwrap_or(1.0));
    if num(b, "deadband").is_some_and(|d| d < 0.0) {
        return bad("param `deadband` must not be negative");
    }
    if num(b, "init").is_some_and(|i| i < lo || i > hi) {
        return bad("param `init` must lie within min..max");
    }
    signal::positive(b)
}

/// Declares the writable tag `<id>.fault`: an analog input, default 0, range `0..=len-1`, naming its modes. It is
/// part of the device's interface, so every compile mode declares it, not only a run.
pub(super) fn declare_fault_tag(doc: &mut Doc, id: &str, modes: &[&str]) {
    let def = InputDef {
        ty: Kind::Analog,
        is_bool: false,
        default: Some(Default_::N(0.0)),
        min: Some(0.0),
        max: Some((modes.len() - 1) as f64),
        units: None,
        modes: Some(modes.iter().map(|m| m.to_string()).collect()),
    };
    doc.inputs.0.push((format!("{id}.fault"), def));
}

/// The mode index a fault tag holds, as an expression: a fractional write acts as the nearest mode.
fn mode_of(id: &str) -> String {
    format!("floor({id}.fault + 0.5)")
}

pub(super) fn lower(d: &super::Diagram, drv: &Drivers, doc: &mut Doc) -> Result<(), String> {
    for b in d.blocks.iter().filter(|b| is_industrial(&b.ty)) {
        // a motor has no fault tag: its `trip` input is how a fault reaches it
        if b.ty == "motor" {
            motor(b, drv, doc);
            continue;
        }
        let tag = format!("{}.fault", b.id);
        if let Some(i) = (d.blocks.iter()).find(|i| i.ty == "input" && text(i, "tag") == Some(&tag))
        {
            return Err(format!(
                "block {}: its fault tag `{tag}` is already the tag of input block {}; rename that tag or remove the block",
                b.id, i.id
            ));
        }
        match b.ty.as_str() {
            "sensor" => sensor(b, drv, doc),
            "belt" => belt(b, drv, doc),
            _ => actuator(b, drv, doc),
        }
    }
    Ok(())
}

/// Where the lag and the held reading start: `init`, else the bottom of the range.
fn init(b: &Block) -> String {
    num_text(
        b,
        if b.params.contains_key("init") {
            "init"
        } else {
            "min"
        },
    )
}

/// The reading before faults: scale, lag, noise, quantising, range (spec steps 1 to 6).
fn reading(b: &Block, u: &str, doc: &mut Doc) -> String {
    let id = &b.id;
    let c = format!(
        "({} * ({u}) + {})",
        opt(b, "gain", 1.0),
        opt(b, "offset", 0.0)
    );
    let y = match b.params.contains_key("t") {
        true => {
            let x = format!("{id}.x");
            ode(
                doc,
                &x,
                init(b),
                format!("({c} - {x}) / {}", num_text(b, "t")),
            );
            x
        }
        false => c,
    };
    let (amp, seed) = (opt(b, "amplitude", 0.0), opt(b, "seed", 0.0));
    let r = match text(b, "noise").unwrap_or("none") {
        "none" => y,
        kind => {
            let clk = format!("{id}.clk");
            ode(doc, &clk, "0".into(), "1".into());
            let j = match kind {
                "jitter" => format!(
                    "{amp} * 0.5 * (sin(7.3 * {clk} + {seed}) + sin(11.9 * {clk} + 1.7 * {seed}))"
                ),
                // ponytail: the sample index assumes the model steps at the file's `dt` (as `zoh` does); the 1e-3 guard keeps it constant over an RK4 step
                _ => format!("{amp} * gauss({seed}, floor({clk} / {:?} + 1e-3))", doc.dt),
            };
            format!("({y} + {j})")
        }
    };
    let r = match b.params.contains_key("step") {
        true => {
            let s = num_text(b, "step");
            format!("(floor({r} / {s} + 0.5) * {s})")
        }
        false => r,
    };
    format!("clamp({r}, {}, {})", num_text(b, "min"), num_text(b, "max"))
}

fn sensor(b: &Block, drv: &Drivers, doc: &mut Doc) {
    let id = &b.id;
    let u = driver(b, drv, "in").expect("a required input is wired");
    let (min, max) = (num_text(b, "min"), num_text(b, "max"));
    let (f, hold, dr) = (mode_of(id), format!("{id}.hold"), format!("{id}.d"));
    let r = reading(b, &u, doc);
    // `hold` tracks the reading while healthy and freezes (rate 0 holds exactly) the instant `stuck` is set
    follow(
        doc,
        &hold,
        init(b),
        r.clone(),
        format!("({f} == 1 ? 0 : {INSTANT})"),
    );
    let rate = match b.params.contains_key("drift_rate") {
        true => num_text(b, "drift_rate"),
        false => format!("(({max} - {min}) / 100)"),
    };
    let span = format!("({max} - {min})");
    follow(
        doc,
        &dr,
        "0".into(),
        format!("({f} == 4 ? {span} : 0)"),
        format!("({f} == 4 ? {rate} : {INSTANT})"),
    );
    declare_fault_tag(doc, id, &SENSOR_MODES);
    let faults = format!(
        "({f} == 1 ? {hold} : ({f} == 2 ? {max} : ({f} == 3 || {f} == 5 ? {min} : clamp({r} + {dr}, {min}, {max}))))"
    );
    out(doc, b, "out", faults);
    out_as(doc, b, "ok", Kind::Binary, format!("({f} == 0)"));
}

/// `position` follows the clamped command at the stroke rate; `stuck` rate 0, `fail_min`/`fail_max` aim at an end.
fn actuator(b: &Block, drv: &Drivers, doc: &mut Doc) {
    let id = &b.id;
    let (min, max) = (opt(b, "min", 0.0), opt(b, "max", 1.0));
    let cmd = driver(b, drv, "cmd").expect("a required input is wired");
    let (f, pos) = (mode_of(id), format!("{id}.position"));
    let cl = format!("clamp({cmd}, {min}, {max})");
    let tgt = format!(
        "({f} == 2 ? {min} : ({f} == 3 ? {max} : ((abs({cl} - {pos}) <= {} && {cl} > {min} && {cl} < {max}) ? {pos} : {cl})))",
        opt(b, "deadband", 0.0)
    );
    let rate = format!("(({max} - {min}) / {})", opt(b, "stroke_s", 10.0));
    let rate = match driver(b, drv, "powered") {
        Some(p) => format!("(({p}) != 0 ? {rate} : 0)"),
        None => rate,
    };
    let rate = format!("({f} == 1 ? 0 : {rate})");
    let init = opt(b, "init", 0.0);
    let init = if b.params.contains_key("init") {
        init
    } else {
        min.clone()
    };
    follow(doc, &pos, init, tgt, rate);
    declare_fault_tag(doc, id, &ACTUATOR_MODES);
    out(doc, b, "error", format!("({cl} - {pos})"));
    out_as(
        doc,
        b,
        "at_limit",
        Kind::Binary,
        format!("({pos} <= {min} || {pos} >= {max})"),
    );
    out_as(doc, b, "ok", Kind::Binary, format!("({f} == 0)"));
}

/// `speed` (per unit) ramps to the clamped `speed_set` while `run`; undervoltage or `trip` while `run` latches
/// `tripped`, which holds the motor off until `run` is false.
fn motor(b: &Block, drv: &Drivers, doc: &mut Doc) {
    let (speed, latch) = (format!("{}.speed", b.id), format!("{}.tripped", b.id));
    let run = driver(b, drv, "run").expect("a required input is wired");
    let run = format!("(({run}) != 0)");
    let under = driver(b, drv, "voltage").map(|v| format!("(({v}) < {})", opt(b, "v_min", 0.9)));
    let trip = driver(b, drv, "trip").map(|t| format!("(({t}) != 0)"));
    let causes: Vec<String> = under.into_iter().chain(trip).collect();
    let bad = match causes.is_empty() {
        true => "0".into(),
        false => causes.join(" || "),
    };
    let fault = format!("(({bad}) || {latch} > 0)");
    follow(
        doc,
        &latch,
        "0".into(),
        format!("(({run} && {fault}) ? 1 : 0)"),
        INSTANT.into(),
    );
    let set = driver(b, drv, "speed_set").unwrap_or_else(|| "1".into());
    let target = format!(
        "(({run} && !{fault}) ? clamp({set}, {}, {}) : 0)",
        opt(b, "min_speed", 0.0),
        opt(b, "max_speed", 1.0)
    );
    // 0 to 1 per unit takes `start_s` up and `stop_s` down
    let rate = format!(
        "({target} > {speed} ? 1 / {} : 1 / {})",
        opt(b, "start_s", 10.0),
        opt(b, "stop_s", 10.0)
    );
    follow(doc, &speed, "0".into(), target, rate);
    out_as(doc, b, "running", Kind::Binary, format!("({speed} > 0)"));
}

/// `speed` follows the clamped `run` at `max_speed / accel_s` (0 while jammed or tripped on overload, less the share
/// `slip` while slipping), `travel` integrates it, and the line `<id>.q` carries the items: one per rising edge of
/// `feed`, leaving when `travel` has moved `length`.
fn belt(b: &Block, drv: &Drivers, doc: &mut Doc) {
    let id = &b.id;
    let run = driver(b, drv, "run").expect("a required input is wired");
    let (f, speed, travel, q) = (
        mode_of(id),
        format!("{id}.speed"),
        format!("{id}.travel"),
        format!("{id}.q"),
    );
    let (vmax, accel) = (num_text(b, "max_speed"), opt(b, "accel_s", 2.0));
    // how much of the demand reaches the belt, by mode: all (ok), all but the share `slip` (slip), none (jam, overload)
    let pace = format!(
        "({f} == 0 ? 1 : ({f} == 2 ? 1 - {} : 0))",
        opt(b, "slip", 0.5)
    );
    follow(
        doc,
        &speed,
        "0".into(),
        format!("(clamp({run}, 0, 1) * {vmax} * {pace})"),
        format!("({vmax} / {accel})"),
    );
    ode(doc, &travel, "0".into(), speed.clone());
    let line = LineDef {
        coord: travel,
        length: num(b, "length").expect("a literal length"),
        put: Src::S(driver(b, drv, "feed").unwrap_or_else(|| "0".into())),
        capacity: num(b, "max_items").map(|c| c as i64),
        pitch: num(b, "pitch"),
        window: num(b, "eye_window"),
    };
    doc.lines.0.push((q.clone(), line));
    declare_fault_tag(doc, id, &BELT_MODES);
    out(doc, b, "count_in", format!("{q}.in"));
    out(doc, b, "count_out", format!("{q}.out"));
    out(doc, b, "on_belt", format!("{q}.on"));
    for (port, slot) in [("eye", "eye"), ("exit", "exit"), ("blocked", "blocked")] {
        out_as(doc, b, port, Kind::Binary, format!("{q}.{slot}"));
    }
    let jam = format!("({f} == 1 && clamp({run}, 0, 1) > 0)");
    out_as(doc, b, "jammed", Kind::Binary, jam);
    // the drive stays tripped whatever `run` says, until the mode is written back to `ok`
    out_as(doc, b, "tripped", Kind::Binary, format!("({f} == 3)"));
}
