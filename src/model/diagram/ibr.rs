//! The inverter-based resource blocks: `pv`, `wind_turbine`, `battery`, `inverter` and `sun` (lowered in `solar`). This module recognises them and
//! checks their parameters and wiring and lowers them; the inverter's lowering lands with its own task and until then errors.

use super::{
    freq, num, num_text, power, signal, solar, text, wecc, Block, Diagram, Doc, Drivers, Param,
};

pub(super) fn is_ibr(ty: &str) -> bool {
    super::group(ty) == "ibr"
}

fn list<'a>(b: &'a Block, k: &str) -> Option<&'a [f64]> {
    let Param::List(v) = b.params.get(k)? else {
        return None;
    };
    Some(v)
}

fn bad(b: &Block, p: &str, m: &str) -> Result<(), String> {
    Err(format!("block {}: param `{p}` {m}", b.id))
}

/// A number param that must satisfy `ok`, when it is given as a number (expressions are not evaluated here).
pub(super) fn must(b: &Block, p: &str, ok: fn(f64) -> bool, m: &str) -> Result<(), String> {
    match num(b, p) {
        Some(v) if !ok(v) => bad(b, p, m),
        _ => Ok(()),
    }
}

/// Block-specific parameter checks that need no other block.
pub(super) fn check(b: &Block) -> Result<(), String> {
    match b.ty.as_str() {
        "pv" => must(b, "kwp", |v| v > 0.0, "must be greater than 0"),
        "wind_turbine" => wind(b).and_then(|()| wake(b)),
        "battery" => battery(b),
        "sun" => solar::check(b),
        _ => inverter(b),
    }
}

fn battery(b: &Block) -> Result<(), String> {
    must(b, "e_mwh", |v| v > 0.0, "must be greater than 0")?;
    must(b, "p_dis_max_mw", |v| v >= 0.0, "must not be negative")?;
    must(b, "p_chg_max_mw", |v| v >= 0.0, "must not be negative")?;
    let eta = |v: f64| v > 0.0 && v <= 1.0;
    must(b, "eta_rt", eta, "must be above 0 and at most 1")?;
    soc_limits(b)
}

/// A param that, when given, must be a literal number (it is read as one, so an expression would silently fall back).
pub(super) fn literal(b: &Block, p: &str) -> Result<(), String> {
    match b.params.contains_key(p) && num(b, p).is_none() {
        true => bad(b, p, "must be a number, not an expression"),
        false => Ok(()),
    }
}

fn soc_limits(b: &Block) -> Result<(), String> {
    literal(b, "soc_min")?;
    literal(b, "soc_max")?;
    let (lo_v, hi_v) = (
        num(b, "soc_min").unwrap_or(0.0),
        num(b, "soc_max").unwrap_or(1.0),
    );
    let unit = |v: f64| (0.0..=1.0).contains(&v);
    must(b, "soc_min", unit, "must be from 0 to 1")?;
    must(b, "soc_max", unit, "must be from 0 to 1")?;
    if lo_v >= hi_v {
        return bad(b, "soc_min", "must be below `soc_max`");
    }
    match num(b, "soc_init") {
        Some(v) if v < lo_v || v > hi_v => {
            bad(b, "soc_init", "must lie between `soc_min` and `soc_max`")
        }
        _ => Ok(()),
    }
}

/// `rrpwr` and `rrpwr_dn`: literal numbers above 0 (`ramp` reads them as numbers, so an expression would drop the ramp).
fn ramp_rates(b: &Block) -> Result<(), String> {
    ["rrpwr", "rrpwr_dn"].iter().try_for_each(|k| {
        literal(b, k)?;
        must(b, k, |v| v > 0.0, "must be greater than 0")
    })
}

/// A lower limit must not exceed the upper one (each with its default when absent or an expression).
pub(super) fn ordered(
    b: &Block,
    (lo, dlo): (&str, f64),
    (hi, dhi): (&str, f64),
) -> Result<(), String> {
    match num(b, lo).unwrap_or(dlo) > num(b, hi).unwrap_or(dhi) {
        true => bad(b, lo, &format!("must not be above `{hi}`")),
        false => Ok(()),
    }
}

/// `tg` above 0, and each of the P and Q limit pairs in order.
fn limits(b: &Block) -> Result<(), String> {
    must(b, "tg", |v| v > 0.0, "must be greater than 0")?;
    ordered(b, ("pmin", -1.0), ("pmax", 1.0))?;
    ordered(b, ("qmin", -1.0), ("qmax", 1.0))
}

/// Frequency-watt droops above 0 and deadbands not negative, over-frequency (`fw`) and under (`uf`), and their `olrt`.
fn watt_checks(b: &Block) -> Result<(), String> {
    for (k, db) in [("fw_k", "fw_db_hz"), ("uf_k", "uf_db_hz")] {
        must(b, k, |v| v > 0.0, "must be greater than 0")?;
        must(b, db, |v| v >= 0.0, "must not be negative")?;
    }
    response_time(b)
}

/// `olrt` above 0, and something for it to slow.
fn response_time(b: &Block) -> Result<(), String> {
    let grid = ["vv_v", "fw_db_hz", "fw_k", "uf_db_hz", "uf_k"];
    if b.params.contains_key("olrt") && !grid.iter().any(|k| b.params.contains_key(*k)) {
        return bad(
            b,
            "olrt",
            "needs volt-var (`vv_v`) or frequency-watt (`fw_k`, `uf_k`)",
        );
    }
    must(b, "olrt", |v| v > 0.0, "must be greater than 0")
}

/// `mode` and the params that belong to other modes only.
fn mode(b: &Block) -> Result<(), String> {
    match refused(b)?
        .iter()
        .flat_map(|(ps, why)| ps.iter().map(move |p| (*p, *why)))
        .find(|(p, _)| b.params.contains_key(*p))
    {
        Some((p, why)) => bad(b, p, why),
        None => forming(b),
    }
}

/// The groups of params that the block's `mode` refuses, each with its reason.
fn refused(b: &Block) -> Result<&'static [(&'static [&'static str], &'static str)], String> {
    const FOLLOWING: &[&str] = &[
        "rrpwr_dn", "vv_v", "vv_q", "fw_db_hz", "fw_k", "uf_db_hz", "uf_k", "olrt",
    ];
    const NOT_FORMING: &[&str] = &["priority", "rrpwr", "qmax", "qmin", "dc_limit"];
    const FORMING: &[&str] = &["h_v", "droop", "v_set"];
    const ONLY_FORMING: &str = "needs `mode: forming`";
    const ONLY_FOLLOWING: &str = "is for `mode: following` only";
    const ONLY_WECC: &str = "needs `mode: wecc`";
    Ok(match text(b, "mode") {
        None | Some("following") => &[(FORMING, ONLY_FORMING), (&wecc::PARAMS, ONLY_WECC)],
        Some("forming") => &[
            (FOLLOWING, ONLY_FOLLOWING),
            (NOT_FORMING, "is for `mode: following` or `mode: wecc`"),
            (&wecc::PARAMS, ONLY_WECC),
        ],
        Some("wecc") => &[(FORMING, ONLY_FORMING), (FOLLOWING, ONLY_FOLLOWING)],
        Some(m) => {
            return Err(format!(
                "block {}: param `mode` is `{m}` (expected following | forming | wecc)",
                b.id
            ));
        }
    })
}

/// A forming inverter needs an inertia; its `mbase` weighs that inertia, so it is a number.
fn forming(b: &Block) -> Result<(), String> {
    if !power::is_forming(b) {
        return Ok(());
    }
    if !b.params.contains_key("h_v") {
        return bad(b, "h_v", "is required with `mode: forming`");
    }
    literal(b, "mbase")?;
    ["h_v", "droop", "v_set"]
        .iter()
        .try_for_each(|p| must(b, p, |v| v > 0.0, "must be greater than 0"))
}

fn inverter(b: &Block) -> Result<(), String> {
    mode(b)?;
    must(b, "mbase", |v| v > 0.0, "must be greater than 0")?;
    watt_checks(b)?;
    limits(b)?;
    ramp_rates(b)?;
    either(b, "dc_limit", ["lagged", "instant"])?;
    either(b, "priority", ["p", "q"])?;
    curve(b)?;
    wecc::check(b)
}

/// The text param `k`, when given, is one of two words.
fn either(b: &Block, k: &str, words: [&str; 2]) -> Result<(), String> {
    match text(b, k) {
        Some(w) if !words.contains(&w) => {
            bad(b, k, &format!("is `{w}` (expected {})", words.join(" | ")))
        }
        _ => Ok(()),
    }
}

/// `vv_v` and `vv_q`: both or neither, four points each, voltages strictly increasing.
fn curve(b: &Block) -> Result<(), String> {
    match (list(b, "vv_v"), list(b, "vv_q")) {
        (None, None) => Ok(()),
        (Some(_), None) => bad(b, "vv_q", "is required with `vv_v`"),
        (None, Some(_)) => bad(b, "vv_v", "is required with `vv_q`"),
        (Some(v), Some(_)) if v.len() != 4 => bad(b, "vv_v", "must have 4 points"),
        (Some(_), Some(q)) if q.len() != 4 => bad(b, "vv_q", "must have 4 points"),
        (Some(v), Some(_)) if !increasing(v) => bad(b, "vv_v", "must be strictly increasing"),
        _ => Ok(()),
    }
}

fn increasing(v: &[f64]) -> bool {
    v.windows(2).all(|w| w[0] < w[1])
}

fn wind(b: &Block) -> Result<(), String> {
    match (list(b, "curve_v"), list(b, "curve_p")) {
        (None, None) => wind_curve(b),
        (Some(_), None) => bad(b, "curve_p", "is required with `curve_v`"),
        (None, Some(_)) => bad(b, "curve_v", "is required with `curve_p`"),
        (Some(v), Some(p)) => wind_table(b, v, p),
    }
}

/// The wake params: none without `upstream`; with it `spacing_m`, `rotor_m` and `ct` are required.
fn wake(b: &Block) -> Result<(), String> {
    const WAKE: [&str; 4] = ["spacing_m", "rotor_m", "ct", "wake_k"];
    let has = |p: &str| b.params.contains_key(p);
    if !has("upstream") {
        return match WAKE.into_iter().find(|p| has(p)) {
            Some(p) => bad(b, p, "needs `upstream`"),
            None => Ok(()),
        };
    }
    if let Some(p) = WAKE[..3].iter().find(|p| !has(p)) {
        return bad(b, p, "is required with `upstream`");
    }
    wake_ranges(b)
}

fn wake_ranges(b: &Block) -> Result<(), String> {
    must(
        b,
        "upstream",
        |v| v.fract() == 0.0 && (1.0..=50.0).contains(&v),
        "must be a whole number from 1 to 50",
    )?;
    for p in ["spacing_m", "rotor_m", "wake_k"] {
        must(b, p, |v| v > 0.0, "must be greater than 0")?;
    }
    must(
        b,
        "ct",
        |v| v > 0.0 && v < 1.0,
        "must be above 0 and below 1",
    )
}

/// The share of the free wind left behind `upstream` turbines `spacing_m` apart: Jensen (Park) deficits added as the
/// root of the sum of squares (Katic), floored at 0. `None` without `upstream`.
fn wake_factor(b: &Block) -> Option<f64> {
    let n = num(b, "upstream")? as u32;
    let v = |k: &str| num(b, k).expect("required with upstream");
    let k = num(b, "wake_k").unwrap_or(0.075);
    let step = 2.0 * k * v("spacing_m") / v("rotor_m");
    let near = 1.0 - (1.0 - v("ct")).sqrt();
    let sum: f64 = (1..=n)
        .map(|j| (near / (1.0 + step * f64::from(j)).powi(2)).powi(2))
        .sum();
    Some((1.0 - sum.sqrt()).max(0.0))
}

/// The cubic curve: all four parameters present and ordered.
fn wind_curve(b: &Block) -> Result<(), String> {
    for p in ["cut_in", "rated_speed", "p_rated_mw"] {
        if !b.params.contains_key(p) {
            return bad(b, p, "is required without a `curve_v` table");
        }
    }
    must(b, "p_rated_mw", |v| v > 0.0, "must be greater than 0")?;
    must(b, "cut_in", |v| v >= 0.0, "must not be negative")?;
    let (ci, rs, co) = (num(b, "cut_in"), num(b, "rated_speed"), num(b, "cut_out"));
    if ci.zip(rs).is_some_and(|(a, c)| a >= c) {
        return bad(b, "cut_in", "must be below `rated_speed`");
    }
    match rs.zip(co).is_some_and(|(a, c)| a >= c) {
        true => bad(b, "rated_speed", "must be below `cut_out`"),
        false => Ok(()),
    }
}

fn wind_table(b: &Block, v: &[f64], p: &[f64]) -> Result<(), String> {
    if v.len() < 2 {
        return bad(b, "curve_v", "needs at least 2 points");
    }
    if v.len() != p.len() {
        return bad(b, "curve_p", "must be as long as `curve_v`");
    }
    if !increasing(v) {
        return bad(b, "curve_v", "must be strictly increasing");
    }
    if p.iter().any(|x| *x < 0.0) {
        return bad(b, "curve_p", "must not be negative");
    }
    match num(b, "cut_out") {
        Some(c) if c <= v[0] => bad(b, "cut_out", "must be above the first `curve_v` point"),
        _ => Ok(()),
    }
}

/// `dc_limit` is about the DC power, so `p_dc` must be wired.
fn dc_limit_wired(b: &Block, p_dc: bool) -> Result<(), String> {
    match text(b, "dc_limit").is_some() && !p_dc {
        true => Err(format!(
            "block {}: `dc_limit` needs `p_dc` wired; it is the DC power that limits `p`",
            b.id
        )),
        false => Ok(()),
    }
}

/// Wiring checks that need the diagram: an inverter has a power source, and one DC source or storage limits, not both.
pub(super) fn check_wires(d: &Diagram) -> Result<(), String> {
    for b in d.blocks.iter().filter(|b| b.ty == "inverter") {
        let wired = |p: &str| d.wires.iter().any(|w| w.to == format!("{}.{p}", b.id));
        if !wired("p_dc") && !wired("p_set") {
            return Err(format!(
                "block {}: wire `p_dc` or `p_set`; an inverter needs a power source",
                b.id
            ));
        }
        dc_limit_wired(b, wired("p_dc"))?;
        if power::is_forming(b) && wired("q_set") {
            return Err(format!(
                "block {}: `q_set` is wired; a forming inverter holds its voltage, so its Q is the solver's",
                b.id
            ));
        }
        if let Some(p) = ["p_hi", "p_lo"].into_iter().find(|p| wired(p)) {
            if wired("p_dc") {
                return Err(format!(
                    "block {}: `p_dc` and `{p}` are both wired; a DC source and storage limits do not mix",
                    b.id
                ));
            }
        }
    }
    Ok(())
}

pub(super) fn lower(d: &Diagram, drv: &Drivers, doc: &mut Doc) -> Result<(), String> {
    let buses = power::inverter_buses(d)?;
    for b in d.blocks.iter().filter(|b| is_ibr(&b.ty)) {
        match b.ty.as_str() {
            "pv" => pv(b, drv, doc),
            "wind_turbine" => wind_turbine(b, drv, doc),
            "battery" => battery_state(d, b, drv, doc),
            "sun" => solar::lower(b, drv, doc),
            _ => either_inverter(d, b, buses[&b.id], drv, doc)?,
        }
    }
    Ok(())
}

/// The lowering of an inverter in its `mode`.
fn either_inverter(
    d: &Diagram,
    b: &Block,
    n: i64,
    drv: &Drivers,
    doc: &mut Doc,
) -> Result<(), String> {
    match text(b, "mode") {
        Some("forming") => former(d, b, n, drv, doc),
        Some("wecc") => wecc::lower(d, b, n, drv, doc),
        _ => inverter_lower(d, b, n, drv, doc),
    }
}

pub(super) fn input(b: &Block, drv: &Drivers, port: &str) -> Option<String> {
    drv.get(&format!("{}.{port}", b.id)).map(|d| d.1.clone())
}

/// `p_dc` and `p_avail` (the same number) and `status` of a source block.
fn source_outs(doc: &mut Doc, b: &Block, p: String, on: String) {
    freq::out(doc, b, "p_dc", p.clone());
    freq::out(doc, b, "p_avail", p);
    freq::out(doc, b, "status", format!("(({on}) ? 1 : 0)"));
}

/// Solar farm: `kwp/1000 * G/1000 * (1 + gamma * (Tcell - 25))` MW, each factor floored at 0.
/// `gamma` -0.004 per degC and `noct` 45 are typical crystalline-silicon values, unverified (no datasheet read).
/// `status` is 1 whenever `G > 0`, even if the temperature factor floors the output to 0.
/// `Tcell` is `t_cell`, else `t_amb + (noct - 20) / 800 * G` (the NOCT relation, 800 W/m2 at NOCT), else 25.
fn pv(b: &Block, drv: &Drivers, doc: &mut Doc) {
    let g = format!("max({}, 0)", input(b, drv, "g").expect("g is wired"));
    let (gamma, noct) = (freq::opt(b, "gamma", -0.004), freq::opt(b, "noct", 45.0));
    let t = match (input(b, drv, "t_cell"), input(b, drv, "t_amb")) {
        (Some(c), _) => c,
        (None, Some(a)) => format!("(({a}) + ({noct} - 20) / 800 * ({g}))"),
        (None, None) => "25".to_string(),
    };
    let p = format!(
        "({} / 1000 * ({g}) / 1000 * max(1 + {gamma} * (({t}) - 25), 0))",
        num_text(b, "kwp")
    );
    source_outs(doc, b, p, format!("({g}) > 0"));
}

/// Piecewise-linear through `(xs, ys)` in `x`, the end values held.
fn pwl(x: &str, xs: &[f64], ys: &[f64]) -> String {
    let seg = (0..xs.len() - 1).map(|i| {
        let slope = (ys[i + 1] - ys[i]) / (xs[i + 1] - xs[i]);
        format!(
            "({x}) <= ({:?}) ? ({:?}) + ({slope:?}) * (({x}) - ({:?})) : ",
            xs[i + 1],
            ys[i],
            xs[i]
        )
    });
    format!(
        "(({x}) <= ({:?}) ? ({:?}) : {}({:?}))",
        xs[0],
        ys[0],
        seg.collect::<String>(),
        ys[ys.len() - 1]
    )
}

/// Wind farm: cubic between `cut_in` and `rated_speed`, `p_rated_mw` to `cut_out`, 0 outside; or the `curve_v` /
/// `curve_p` table (0 below its first point, last value held). Hard cut-out, no hysteresis. With `upstream`, `v` is
/// the wind at this rotor, `v` times `wake_factor`.
fn wind_turbine(b: &Block, drv: &Drivers, doc: &mut Doc) {
    let v = input(b, drv, "v").expect("v is wired");
    let v = match wake_factor(b) {
        Some(f) => format!("(({v}) * {f:?})"),
        None => v,
    };
    let cut_out = num_text(b, "cut_out");
    let (p, lo) = match (list(b, "curve_v"), list(b, "curve_p")) {
        (Some(xs), Some(ys)) => (pwl(&v, xs, ys), format!("{:?}", xs[0])),
        _ => {
            let (ci, rs) = (num_text(b, "cut_in"), num_text(b, "rated_speed"));
            let (cube, rated) = (|x: &str| format!("pow({x}, 3)"), num_text(b, "p_rated_mw"));
            let ramp = format!(
                "{rated} * ({} - {}) / ({} - {})",
                cube(&v),
                cube(&ci),
                cube(&rs),
                cube(&ci)
            );
            (format!("(({v}) >= {rs} ? {rated} : {ramp})"), ci)
        }
    };
    let on = format!("({v}) >= ({lo}) && ({v}) < {cut_out}");
    source_outs(doc, b, format!("(({on}) ? {p} : 0)"), on);
}

/// Battery: `soc' = -(p / eta_d if p > 0 else p * eta_c) / (e_mwh * 3600)`, `p` in MW with discharge positive, the
/// state hard-clamped to `[soc_min, soc_max]`. `eta_c = eta_d = sqrt(eta_rt)`, `eta_rt` 0.9. Availability is what the
/// charge left above `soc_min` (below `soc_max`) delivers (takes) in one step `dt`, capped at the power rating, so
/// following it never crosses a limit. `status` is 1 while it can discharge or charge.
fn battery_state(d: &Diagram, b: &Block, drv: &Drivers, doc: &mut Doc) {
    let x = format!("{}.soc", b.id);
    let p = input(b, drv, "p").expect("p is wired");
    let (e, eta) = (num_text(b, "e_mwh"), freq::opt(b, "eta_rt", 0.9));
    let (lo, hi) = (
        num(b, "soc_min").unwrap_or(0.0),
        num(b, "soc_max").unwrap_or(1.0),
    );
    // the default start is 0.5, pulled inside the limits when they exclude it
    let init = match b.params.contains_key("soc_init") {
        true => num_text(b, "soc_init"),
        false => format!("({:?})", 0.5f64.clamp(lo, hi)),
    };
    let sq = format!("sqrt({eta})");
    let f = format!("-(({p}) > 0 ? ({p}) / {sq} : ({p}) * {sq}) / ({e} * 3600)");
    signal::ode(doc, &x, init, f);
    let s = doc.states.0.last_mut().expect("just pushed");
    (s.1.min, s.1.max) = (Some(lo), Some(hi));
    let dt = format!("{:?}", d.dt);
    let dis = format!(
        "min(max(({x} - {lo:?}) * {e} * 3600 * {sq} / {dt}, 0), {})",
        num_text(b, "p_dis_max_mw")
    );
    let chg = format!(
        "min(max(({hi:?} - {x}) * {e} * 3600 / ({sq} * {dt}), 0), {})",
        num_text(b, "p_chg_max_mw")
    );
    // `{id}.soc` is published as the state itself
    freq::out(doc, b, "p_dis_avail", dis);
    freq::out(doc, b, "p_chg_avail", chg);
    let on = format!("({0}.p_dis_avail > 0 || {0}.p_chg_avail > 0)", b.id);
    freq::out(doc, b, "status", format!("({on} ? 1 : 0)"));
}

/// `lo <= x <= hi`; a reversed pair gives `hi`.
pub(super) fn clamp(x: &str, lo: &str, hi: &str) -> String {
    format!("clamp({x}, {lo}, {hi})")
}

/// The room the other axis leaves inside a circle of radius `mb`: `sqrt(mb^2 - used^2)`.
fn room(mb: &str, used: &str) -> String {
    format!("sqrt(max({mb} * {mb} - ({used}) * ({used}), 0))")
}

/// Grid-following inverter on a pq bus: injects `p` and `q` as a negative share of the bus load (see
/// `power::drive_inverters`), each the lag (`tg`, default 0.02 s, at least `2*dt`) of its target.
/// P target: `p_dc` (floored at 0) or `min(p_set, p_dc)` for a DC source; else `p_set` clamped to `[p_lo, p_hi]`,
/// which default to `[pmin, pmax] * mbase` (pmin -1, pmax 1). Q target: `q_set` (0 when unwired) clamped to
/// `[qmin, qmax] * mbase` (-1, 1). Then the MVA limit, `priority` p (default) or q keeping its axis whole and the
/// other inside the circle `sqrt(mbase^2 - kept^2)`. Both lags share one time constant, so the lagged pair stays
/// inside the circle too. A dead bus (`voltage < 0.01`) or `enable` 0 targets 0 and reads 0; `p_curt` is then the
/// whole `p_avail` of a DC source and 0 otherwise.
/// Grid response: volt-var adds `mbase * pwl(v)` to the Q demand before its clamp (`vv_v`/`vv_q`, 4 points, end values
/// held, no default curve; the IEEE 1547-2018 Table 8 points are cited in docs/studio.md); frequency-
/// watt (see `freq_watt`) acts on the P target before the MVA limit; `rrpwr` / `rrpwr_dn` (pu of `mbase` per s)
/// clamp the P state's derivative (REGC_A `Rrpwr` limits only the rise; the fall limit here is our own). `dc_limit: instant` cuts the lagged P to
/// `p_avail`, so no step gives more than the DC side has; by default the lag alone brings it down. `hz` is the bus's island frequency.
fn inverter_lower(
    d: &Diagram,
    b: &Block,
    n: i64,
    drv: &Drivers,
    doc: &mut Doc,
) -> Result<(), String> {
    let id = &b.id;
    let (volt, mb) = (power::bus_tag(n, "voltage"), num_text(b, "mbase"));
    let enable = input(b, drv, "enable").map_or(String::new(), |e| format!(" && ({e}) != 0"));
    let live = format!("({volt} >= 0.01{enable})");
    let unit = |k: &str, default: f64| format!("{} * {mb}", freq::opt(b, k, default));
    let (avail, want, floor, ceil) = p_target(b, drv, &mb);
    let (hz, f0) = hz_of(d, n)?;
    let full = freq_watt(b, &want, &floor, &ceil, &hz, &f0);
    let want = slow_watt(d, b, doc, &live, (&want, full, &floor, &ceil));
    let vv = match (list(b, "vv_v"), list(b, "vv_q")) {
        (Some(xs), Some(ys)) => {
            let q = format!("{mb} * {}", pwl(&volt, xs, ys));
            format!(" + {}", slowed(d, b, doc, &live, "qgr", q))
        }
        _ => String::new(),
    };
    let q = clamp(
        &format!("{}{vv}", input(b, drv, "q_set").unwrap_or("0".into())),
        &unit("qmin", -1.0),
        &unit("qmax", 1.0),
    );
    let (pt, qt) = mva_limit(text(b, "priority") == Some("q"), &want, &q, &mb);
    let tg = lag_time(d, b, "tg");
    for (axis, target) in [("p", pt), ("q", qt)] {
        let x = format!("{id}.{axis}st");
        let lag = format!("(({live} ? {target} : 0) - {x}) / {tg}");
        let f = match axis {
            "p" => ramp(b, &mb, lag),
            _ => lag,
        };
        let y = within_dc(b, axis, &x, &avail);
        signal::ode(doc, &x, "0".into(), f);
        freq::out(doc, b, axis, format!("({live} ? {y} : 0)"));
    }
    tail(doc, b, drv, avail, &live, volt, hz);
    Ok(())
}

/// The outputs a pq-bus inverter has beside `p` and `q`: `p_avail`, `p_curt`, `status`, `v`, `hz`.
pub(super) fn tail(
    doc: &mut Doc,
    b: &Block,
    drv: &Drivers,
    avail: String,
    live: &str,
    volt: String,
    hz: String,
) {
    let (curt, dead_curt) = curtailment(b, drv, &num_text(b, "mbase"), &avail);
    freq::out(doc, b, "p_avail", avail);
    freq::out(doc, b, "p_curt", format!("({live} ? {curt} : {dead_curt})"));
    freq::out(doc, b, "status", format!("({live} ? 1 : 0)"));
    freq::out(doc, b, "v", volt);
    freq::out(doc, b, "hz", hz);
}

/// The state `x` of an axis as delivered: with `dc_limit: instant`, P is no more than the DC side has now.
pub(super) fn within_dc(b: &Block, axis: &str, x: &str, avail: &str) -> String {
    match axis == "p" && text(b, "dc_limit") == Some("instant") {
        true => format!("min({x}, {avail})"),
        false => x.into(),
    }
}

/// Grid-forming inverter (virtual synchronous machine at phasor level): a unit of its island, so its gen row and its
/// speed and angle come from the generator path (`power::former_row`, `freq::frequency`). Here: its droop
/// `pm' = (P_set - (mbase / droop) * dw - pm) / tg`, the target bounded by what the source has and by `mbase`, and
/// `run`, which takes the unit out of service on `enable` 0 or with nothing to give (`ceiling <= 0`) unless `p_set`
/// asks to charge. `p` and `q` are what the solver gives the unit, which `pm` does not bound.
fn former(d: &Diagram, b: &Block, n: i64, drv: &Drivers, doc: &mut Doc) -> Result<(), String> {
    let id = &b.id;
    let name = power::gen_devices(d)?[id].1.clone();
    let mb = num_text(b, "mbase");
    let (avail, want, floor, ceil) = p_target(b, drv, &mb);
    let (floor, ceil) = (format!("max({floor}, -{mb})"), format!("min({ceil}, {mb})"));
    let droop = freq::the_frequency(d)?.map_or(String::new(), |sf| {
        let (k, dw) = (freq::opt(b, "droop", 0.05), freq::dw_state(sf, b));
        format!(" - ({mb} / {k}) * {dw}")
    });
    let target = clamp(&format!("{want}{droop}"), &floor, &ceil);
    let (x, tg) = (format!("{id}.pst"), lag_time(d, b, "tg"));
    signal::ode(doc, &x, "0".into(), format!("({target} - {x}) / {tg}"));
    doc.seeds.push((x, target));
    let enable = input(b, drv, "enable").map_or(String::new(), |e| format!("({e}) != 0 && "));
    let run = format!("(({enable}({ceil} > 0 || ({want} < 0 && {floor} < 0))) ? 1 : 0)");
    freq::out(doc, b, "run", run);
    let volt = power::bus_tag(n, "voltage");
    freq::out(doc, b, "online", format!("`{name}`.active && {volt} > 0"));
    freq::out(doc, b, "island", format!("`{name}`.island"));
    let live = format!("{id}.online");
    freq::out(doc, b, "p", format!("({live} ? `{name}`.mw : 0)"));
    freq::out(doc, b, "q", format!("({live} ? `{name}`.mvar : 0)"));
    let (curt, dead_curt) = curtailment(b, drv, &mb, &avail);
    freq::out(doc, b, "p_avail", avail);
    freq::out(doc, b, "p_curt", format!("({live} ? {curt} : {dead_curt})"));
    freq::out(doc, b, "status", format!("({live} ? 1 : 0)"));
    freq::out(doc, b, "v", volt);
    freq::out(doc, b, "hz", hz_of(d, n)?.0);
    Ok(())
}

/// An inverter lag `k` (`tg`, `trv`, `tpord`): 0.02 s by default, at least two steps.
pub(super) fn lag_time(d: &Diagram, b: &Block, k: &str) -> String {
    format!("max({}, {:?})", freq::opt(b, k, 0.02), 2.0 * d.dt)
}

/// `p_curt` live and dead. A DC source: what is available and not delivered. Else what `p_set` asked for (cut to the
/// upper limit, `p_hi` or `pmax * mbase`) and was not delivered; idle and charging read 0.
fn curtailment(b: &Block, drv: &Drivers, mb: &str, avail: &str) -> (String, String) {
    let p = format!("{}.p", b.id);
    if input(b, drv, "p_dc").is_some() {
        return (format!("max({avail} - {p}, 0)"), avail.into());
    }
    let set = input(b, drv, "p_set").expect("check_wires: no p_dc, so p_set is wired");
    let hi =
        input(b, drv, "p_hi").unwrap_or_else(|| format!("{} * {mb}", freq::opt(b, "pmax", 1.0)));
    (
        format!("max(min({set}, {hi}) - max({p}, 0), 0)"),
        "0".into(),
    )
}

/// `(hz, f0)` of the inverter's island: `f0 * (1 + dw)` of its bus's island with a `system_frequency` block, else 60.
pub(super) fn hz_of(d: &Diagram, n: i64) -> Result<(String, String), String> {
    Ok(match freq::the_frequency(d)? {
        Some(sf) => {
            let f0 = freq::opt(sf, "f0", 60.0);
            let dw = freq::island_dw(d, sf, &power::bus_tag(n, "island"));
            (format!("({f0} * (1 + {dw}))"), f0)
        }
        None => ("60".into(), "60".into()),
    })
}

/// `(deadband, droop)` of one side of frequency-watt, 0.036 Hz and 0.05 by default; `None` when neither is given.
fn droop(b: &Block, db: &str, k: &str) -> Option<(String, String)> {
    (b.params.contains_key(db) || b.params.contains_key(k))
        .then(|| (freq::opt(b, db, 0.036), freq::opt(b, k, 0.05)))
}

/// Frequency-watt, each side on when its deadband or droop is given (0.036 Hz and 0.05 by default). IEEE 1547-2018
/// frequency-droop: power is per unit of the rating, so the change is `mbase * (|hz - f0| - db) / (f0 * k)` MW whatever
/// the target is. Over (`fw`): above `f0 + db` the target falls by it, no lower than `floor`; a target already below
/// `floor` (`p_lo` above `p_hi`) stays. Under (`uf`): below `f0 - db` it rises by it, no higher than `ceil`. An idle or
/// charging (0 or negative) target moves the same way. The equations and their per-unit bases are Table 23 as printed in
/// the standard's errata of 4 June 2018; the errata does not give the two defaults (docs/studio.md).
fn freq_watt(b: &Block, want: &str, floor: &str, ceil: &str, hz: &str, f0: &str) -> String {
    let (mut want, mb) = (want.to_string(), num_text(b, "mbase"));
    if let Some((db, k)) = droop(b, "fw_db_hz", "fw_k") {
        let cut = format!("(({hz}) - {f0} - {db})");
        want = format!(
            "({cut} > 0 ? min(({want}), max(({want}) - {mb} * {cut} / ({f0} * {k}), {floor})) : ({want}))"
        );
    }
    if let Some((db, k)) = droop(b, "uf_db_hz", "uf_k") {
        let dip = format!("({f0} - {db} - ({hz}))");
        want =
            format!("({dip} > 0 ? min(({want}) + {mb} * {dip} / ({f0} * {k}), {ceil}) : ({want}))");
    }
    want
}

/// `e`, a change that volt-var or frequency-watt asks for, behind the open loop response time `olrt` (s to 90% of a
/// step) in the state `<id>.<x>`; `e` itself when `olrt` is absent. The lag `tg` comes after it and delays the answer by
/// about `tg`, so this lag gets the rest: `(olrt - tg) / ln 10`, at least two steps.
fn slowed(d: &Diagram, b: &Block, doc: &mut Doc, live: &str, x: &str, e: String) -> String {
    if !b.params.contains_key("olrt") {
        return e;
    }
    let (x, olrt, tg) = (
        format!("{}.{x}", b.id),
        num_text(b, "olrt"),
        lag_time(d, b, "tg"),
    );
    let t = format!(
        "max(({olrt} - {tg}) / {:?}, {:?})",
        std::f64::consts::LN_10,
        2.0 * d.dt
    );
    signal::ode(
        doc,
        &x,
        "0".into(),
        format!("(({live} ? {e} : 0) - {x}) / {t}"),
    );
    x
}

/// The P target `full` of `freq_watt` with its change from `want` behind `olrt`; `want` itself moves at once. The late
/// change keeps to the bounds of `freq_watt`: down no lower than `floor`, up no higher than `ceil`.
fn slow_watt(
    d: &Diagram,
    b: &Block,
    doc: &mut Doc,
    live: &str,
    (want, full, floor, ceil): (&str, String, &str, &str),
) -> String {
    if !b.params.contains_key("olrt") || full == want {
        return full;
    }
    let x = slowed(d, b, doc, live, "pgr", format!("({full} - ({want}))"));
    format!(
        "({x} < 0 ? min(({want}), max(({want}) + {x}, {floor})) : min(({want}) + {x}, max(({want}), {ceil})))"
    )
}

/// The P state's derivative limited to `rrpwr` pu of `mbase` per second up and `rrpwr_dn` (default `rrpwr`) down.
fn ramp(b: &Block, mb: &str, lag: String) -> String {
    let rate = |k: &str| num(b, k).map(|v| format!("{v:?} * {mb}"));
    let up = rate("rrpwr");
    let dn = rate("rrpwr_dn").or_else(|| up.clone());
    match (up, dn) {
        (None, None) => lag,
        (up, dn) => format!(
            "clamp({lag}, -({}), {})",
            dn.unwrap_or("1e9".into()),
            up.unwrap_or("1e9".into())
        ),
    }
}

/// `(p_avail, P target, lower floor, upper ceiling)` before frequency-watt and the MVA limit.
pub(super) fn p_target(b: &Block, drv: &Drivers, mb: &str) -> (String, String, String, String) {
    let unit = |k: &str, default: f64| format!("{} * {mb}", freq::opt(b, k, default));
    let (pset, hi) = (input(b, drv, "p_set"), input(b, drv, "p_hi"));
    let Some(dc) = input(b, drv, "p_dc") else {
        let lo = input(b, drv, "p_lo").unwrap_or_else(|| unit("pmin", -1.0));
        let ceil = hi.clone().unwrap_or_else(|| unit("pmax", 1.0));
        let want = clamp(&pset.unwrap_or_default(), &lo, &ceil);
        return (hi.map_or("0".into(), |h| format!("({h})")), want, lo, ceil);
    };
    let avail = format!("max({dc}, 0)");
    let want = pset.map_or(avail.clone(), |s| format!("max(min({s}, {avail}), 0)"));
    (avail.clone(), want, "0".into(), avail)
}

/// The targets `(p, q)` inside the circle of radius `mb`: the priority axis keeps its value (cut to `mb`), the other
/// takes what is left.
pub(super) fn mva_limit(q_first: bool, p: &str, q: &str, mb: &str) -> (String, String) {
    let neg = format!("-{mb}");
    let (kept, other) = match q_first {
        true => (q, p),
        false => (p, q),
    };
    let kept = clamp(kept, &neg, mb);
    let r = room(mb, &kept);
    let other = clamp(other, &format!("-{r}"), &r);
    match q_first {
        true => (other, kept),
        false => (kept, other),
    }
}
