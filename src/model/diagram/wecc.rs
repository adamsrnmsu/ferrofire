//! `mode: wecc` of the inverter: the electrical control, converter and plant behavior of REEC_A, REGC_A and REPC_A
//! that one power flow per step can show. Currents in pu of `mbase`, `iq` positive when it injects reactive power.
//! Our reading of secondary sources, not a validated WECC model
//! (docs/superpowers/specs/2026-12-24-wecc-inverter-design.md).

use super::ibr::{self, literal, must, ordered};
use super::{freq, num, num_text, power, signal, text, Block, Diagram, Doc, Drivers};

/// The params only this mode has; all are literal numbers (registry kind `Const`).
pub(super) const PARAMS: [&str; 24] = [
    "imax", "trv", "tpord", "vdip", "vup", "kqv", "dbd1", "dbd2", "iqh1", "iql1", "vref0", "dpmax",
    "dpmin", "kp", "ki", "kc", "vref", "dbd", "tfltr", "vfrz", "ddn", "dup", "fdbd1", "fdbd2",
];

/// In `mode: wecc` only: the ranges of its params; `qmin` and `qmax` are literal numbers here.
pub(super) fn check(b: &Block) -> Result<(), String> {
    if text(b, "mode") != Some("wecc") {
        return Ok(());
    }
    literal(b, "qmin")?;
    literal(b, "qmax")?;
    gains(b)?;
    signs(b)?;
    ordered(b, ("vdip", 0.8), ("vup", 1.2))?;
    ordered(b, ("iql1", -999.0), ("iqh1", 999.0))
}

/// Limits and time constants are above 0; gains and the plant dead band are 0 or more.
fn gains(b: &Block) -> Result<(), String> {
    for p in ["imax", "trv", "tpord", "tfltr"] {
        must(b, p, |v| v > 0.0, "must be greater than 0")?;
    }
    for p in ["kqv", "kp", "ki", "kc", "dbd", "ddn", "dup"] {
        must(b, p, |v| v >= 0.0, "must not be negative")?;
    }
    Ok(())
}

/// The lower edge of each dead band and of the power order rate is 0 or less, the upper one 0 or more.
fn signs(b: &Block) -> Result<(), String> {
    for p in ["dbd1", "fdbd1", "dpmin"] {
        must(b, p, |v| v <= 0.0, "must not be above 0")?;
    }
    for p in ["dbd2", "fdbd2", "dpmax"] {
        must(b, p, |v| v >= 0.0, "must not be below 0")?;
    }
    Ok(())
}

/// The names the equations of one inverter share.
struct Unit {
    /// Bus voltage tag.
    volt: String,
    /// Bus at 0.01 pu or more and `enable` not 0.
    live: String,
    /// The voltage behind `trv`, and the same floored at 0.01 to divide by.
    vf: String,
    vfm: String,
    /// `dip = vf < vdip or vf > vup`.
    dip: String,
}

fn unit(b: &Block, n: i64, drv: &Drivers) -> Unit {
    let volt = power::bus_tag(n, "voltage");
    let enable = ibr::input(b, drv, "enable").map_or(String::new(), |e| format!(" && ({e}) != 0"));
    let vf = format!("{}.vf", b.id);
    let (lo, hi) = (freq::opt(b, "vdip", 0.8), freq::opt(b, "vup", 1.2));
    Unit {
        live: format!("({volt} >= 0.01{enable})"),
        vfm: format!("max({vf}, 0.01)"),
        dip: format!("({vf} < {lo} || {vf} > {hi})"),
        volt,
        vf,
    }
}

pub(super) fn lower(
    d: &Diagram,
    b: &Block,
    n: i64,
    drv: &Drivers,
    doc: &mut Doc,
) -> Result<(), String> {
    let u = unit(b, n, drv);
    let mb = num_text(b, "mbase");
    let (avail, want, floor, ceil) = ibr::p_target(b, drv, &mb);
    let (hz, f0) = ibr::hz_of(d, n)?;
    signal::ode(
        doc,
        &u.vf,
        u.volt.clone(),
        format!("({} - {}) / {}", u.volt, u.vf, ibr::lag_time(d, b, "trv")),
    );
    doc.seeds.push((u.vf.clone(), u.volt.clone()));
    let p = frequency_droop(b, want, (&floor, &ceil), (&hz, &f0), &mb);
    power_order(d, b, &u, &format!("({p}) / {mb}"), doc);
    let qref = q_reference(d, b, drv, &u, &mb, doc);
    currents(d, b, &u, commands(b, &u, &qref), doc);
    outputs(b, &u, &mb, &avail, doc);
    ibr::tail(doc, b, drv, avail, &u.live, u.volt, hz);
    Ok(())
}

/// `pord` follows the P reference with the lag `tpord` inside the rates `[dpmin, dpmax]`; a live dip freezes it.
fn power_order(d: &Diagram, b: &Block, u: &Unit, pref: &str, doc: &mut Doc) {
    let x = format!("{}.pord", b.id);
    let (live, dip, t) = (&u.live, &u.dip, ibr::lag_time(d, b, "tpord"));
    let (lo, hi) = (freq::opt(b, "dpmin", -999.0), freq::opt(b, "dpmax", 999.0));
    let f = format!("{live} && {dip} ? 0 : clamp((({live} ? {pref} : 0) - {x}) / {t}, {lo}, {hi})");
    signal::ode(doc, &x, "0".into(), f);
}

/// The plant frequency droop on the P target in MW, on when `ddn` or `dup` is given:
/// `ef = (f0 - hz) / f0`, `dP = ddn * min(ef - fdbd1, 0) + dup * max(ef - fdbd2, 0)` pu of `mbase`.
fn frequency_droop(
    b: &Block,
    want: String,
    (floor, ceil): (&str, &str),
    (hz, f0): (&str, &str),
    mb: &str,
) -> String {
    if !["ddn", "dup"].iter().any(|k| b.params.contains_key(*k)) {
        return want;
    }
    let p = |k| freq::opt(b, k, 0.0);
    let ef = format!("(({f0} - {hz}) / {f0})");
    let dp = format!(
        "{} * min({ef} - {}, 0) + {} * max({ef} - {}, 0)",
        p("ddn"),
        p("fdbd1"),
        p("dup"),
        p("fdbd2")
    );
    ibr::clamp(&format!("({want}) + {mb} * ({dp})"), floor, ceil)
}

/// `Qref` in pu of `mbase`: `q_set / mbase`, plus the plant voltage loop when `kp` or `ki` is given, inside
/// `[qmin, qmax]`. The loop: `e = deadband(vref - (vflt + kc * qflt), -dbd, dbd)`, `vflt` and `qflt` the voltage and
/// `q / mbase` behind `tfltr`; `Qref = q_set / mbase + kp * e + qi`.
fn q_reference(d: &Diagram, b: &Block, drv: &Drivers, u: &Unit, mb: &str, doc: &mut Doc) -> String {
    let q_set = ibr::input(b, drv, "q_set").unwrap_or("0".into());
    let (qmin, qmax) = (freq::opt(b, "qmin", -1.0), freq::opt(b, "qmax", 1.0));
    let mut q = format!("({q_set}) / {mb}");
    if ["kp", "ki"].iter().any(|k| b.params.contains_key(*k)) {
        let t = ibr::lag_time(d, b, "tfltr");
        let (vflt, qflt) = (format!("{}.vflt", b.id), format!("{}.qflt", b.id));
        let fv = format!("({} - {vflt}) / {t}", u.volt);
        signal::ode(doc, &vflt, u.volt.clone(), fv);
        doc.seeds.push((vflt.clone(), u.volt.clone()));
        let fq = format!("({}.q / {mb} - {qflt}) / {t}", b.id);
        signal::ode(doc, &qflt, "0".into(), fq);
        let dbd = freq::opt(b, "dbd", 0.0);
        let e = format!(
            "({} - ({vflt} + {} * {qflt}))",
            freq::opt(b, "vref", 1.0),
            freq::opt(b, "kc", 0.0)
        );
        let e = deadband(&e, &format!("-{dbd}"), &dbd);
        q = format!("{q} + {} * {e}", freq::opt(b, "kp", 0.0));
        if num(b, "ki").is_some_and(|k| k > 0.0) {
            q = format!("{q} + {}", integral(b, u, &e, doc));
        }
    }
    ibr::clamp(&q, &qmin, &qmax)
}

/// The state `qi' = ki * e`, kept in `[qmin, qmax]`, frozen while `v < vfrz` or not live.
fn integral(b: &Block, u: &Unit, e: &str, doc: &mut Doc) -> String {
    let x = format!("{}.qi", b.id);
    let f = format!(
        "{} && {} >= {} ? {} * {e} : 0",
        u.live,
        u.volt,
        freq::opt(b, "vfrz", 0.8),
        num_text(b, "ki")
    );
    signal::ode(doc, &x, "0".into(), f);
    let s = doc.states.0.last_mut().expect("just pushed");
    s.1.min = Some(num(b, "qmin").unwrap_or(-1.0));
    s.1.max = Some(num(b, "qmax").unwrap_or(1.0));
    x
}

/// The dead band in its offset form: 0 from `lo` to `hi`, outside the distance to the edge.
fn deadband(x: &str, lo: &str, hi: &str) -> String {
    format!("(max({x} - {hi}, 0) + min({x} - {lo}, 0))")
}

/// The `(ip, iq)` commands after the current limit: `pord / vf` and `Qref / vf`, plus the dip injection on `iq`.
fn commands(b: &Block, u: &Unit, qref: &str) -> (String, String) {
    let ip = format!("{}.pord / {}", b.id, u.vfm);
    let iq = format!("{qref} / {} + ({} ? {} : 0)", u.vfm, u.dip, injection(b, u));
    limit(b, &ip, &iq)
}

/// `clamp(kqv * deadband(vref0 - vf, dbd1, dbd2), iql1, iqh1)`, the dead band in its offset form.
fn injection(b: &Block, u: &Unit) -> String {
    let p = |k, default| freq::opt(b, k, default);
    let e = format!("({} - {})", p("vref0", 1.0), u.vf);
    let db = deadband(&e, &p("dbd1", -0.02), &p("dbd2", 0.02));
    ibr::clamp(
        &format!("{} * {db}", p("kqv", 1.0)),
        &p("iql1", -999.0),
        &p("iqh1", 999.0),
    )
}

/// The current limit: `imax` as the radius, the `priority` axis kept whole.
fn limit(b: &Block, ip: &str, iq: &str) -> (String, String) {
    let q_first = text(b, "priority") == Some("q");
    ibr::mva_limit(q_first, ip, iq, &freq::opt(b, "imax", 1.0))
}

/// The states `ip` and `iq`: the lag `tg` of the commands (0 when not live); `rrpwr` bounds a rising `ip` only.
fn currents(d: &Diagram, b: &Block, u: &Unit, cmd: (String, String), doc: &mut Doc) {
    let tg = ibr::lag_time(d, b, "tg");
    for (axis, target) in [("ip", cmd.0), ("iq", cmd.1)] {
        let x = format!("{}.{axis}", b.id);
        let lag = format!("(({} ? {target} : 0) - {x}) / {tg}", u.live);
        let f = match num(b, "rrpwr").filter(|_| axis == "ip") {
            Some(r) => format!("clamp({lag}, -1e9, {r:?})"),
            None => lag,
        };
        signal::ode(doc, &x, "0".into(), f);
    }
}

/// `p` and `q`: the lagged pair, limited again so that no ramp can take it past `imax`, times `v * mbase`.
fn outputs(b: &Block, u: &Unit, mb: &str, avail: &str, doc: &mut Doc) {
    let (ip, iq) = limit(b, &format!("{}.ip", b.id), &format!("{}.iq", b.id));
    for (axis, i) in [("p", ip), ("q", iq)] {
        let y = ibr::within_dc(b, axis, &format!("{i} * {} * {mb}", u.volt), avail);
        freq::out(doc, b, axis, format!("({} ? {y} : 0)", u.live));
    }
}
