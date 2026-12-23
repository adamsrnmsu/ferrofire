//! Inverter-based resource blocks (ibr plan task 1): the registry rows and their validation.
use ferrofire::model::diagram::registry;
use ferrofire::model::{Model, Value};

const IEEE9: &str = include_str!("../data/models/ieee9.yaml");

fn constant(id: &str) -> String {
    format!("{{id: {id}, type: constant, params: {{value: 1}}}}")
}

/// A diagram holding block `x` of type `ty` with `params`, each port in `wired` driven by a constant.
fn one(ty: &str, params: &str, wired: &[&str]) -> String {
    let mut blocks = vec![format!("{{id: x, type: {ty}, params: {{{params}}}}}")];
    let mut wires = vec![];
    for p in wired {
        blocks.push(constant(&format!("c_{p}")));
        wires.push(format!("{{from: c_{p}.out, to: x.{p}}}"));
    }
    format!(
        "version: 2\ndt: 0.1\nblocks: [{}]\nwires: [{}]\n",
        blocks.join(", "),
        wires.join(", ")
    )
}

/// The load error naming block `x` and each of `words`; panics if it loads or fails otherwise.
fn fails(yaml: &str, words: &[&str]) {
    let e = Model::load(yaml).err().expect("should fail");
    assert!(
        e.contains("block x") && words.iter().all(|w| e.contains(w)),
        "{e}\n{yaml}"
    );
}

/// The checks pass: the model loads, or stops only at the lowering of an inverter with no bus.
fn passes(yaml: &str) {
    match Model::load(yaml) {
        Ok(_) => {}
        // a lone inverter has no bus to lower onto
        Err(e) => assert!(e.contains("terminal `t` is not connected"), "{e}\n{yaml}"),
    }
}

#[test]
fn registry_lists_the_ibr_group() {
    assert_eq!(registry().len(), 50);
    let ibr: Vec<_> = registry().iter().filter(|t| t.group == "ibr").collect();
    assert_eq!(
        ibr.iter().map(|t| t.name).collect::<Vec<_>>(),
        ["pv", "wind_turbine", "battery", "inverter"]
    );
    let ports = |n: &str| {
        let t = ibr.iter().find(|t| t.name == n).unwrap();
        (t.ports.iter())
            .map(|p| (p.name, p.optional))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        ports("pv"),
        [
            ("g", false),
            ("t_cell", true),
            ("t_amb", true),
            ("p_dc", false),
            ("p_avail", false),
            ("status", false)
        ]
    );
    assert_eq!(
        ports("wind_turbine"),
        [
            ("v", false),
            ("p_dc", false),
            ("p_avail", false),
            ("status", false)
        ]
    );
    assert_eq!(
        ports("battery"),
        [
            ("p", false),
            ("soc", false),
            ("p_dis_avail", false),
            ("p_chg_avail", false),
            ("status", false)
        ]
    );
    let inv = ports("inverter");
    let names: Vec<_> = inv.iter().map(|p| p.0).collect();
    assert_eq!(
        names,
        [
            "t", "p_dc", "p_set", "p_hi", "p_lo", "q_set", "enable", "p", "q", "p_avail", "p_curt",
            "status", "hz", "v"
        ]
    );
    assert!(inv[1..=6].iter().all(|p| p.1));
    assert!(inv[7..].iter().all(|p| !p.1));
    let params = |n: &str| {
        let t = ibr.iter().find(|t| t.name == n).unwrap();
        (t.params.iter())
            .map(|p| (p.name, p.required))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        params("pv"),
        [("kwp", true), ("gamma", false), ("noct", false)]
    );
    assert_eq!(params("wind_turbine")[3], ("cut_out", true));
    assert_eq!(
        params("battery")[..3],
        [
            ("e_mwh", true),
            ("p_dis_max_mw", true),
            ("p_chg_max_mw", true)
        ]
    );
    assert_eq!(params("inverter")[0], ("mbase", true));
}

#[test]
fn an_inverter_needs_a_bus() {
    let e = Model::load(&one("inverter", "mbase: 10", &["p_set"]))
        .err()
        .unwrap();
    assert!(
        e.contains("block x") && e.contains("terminal `t` is not connected"),
        "{e}"
    );
}

#[test]
fn bad_wind_tables_are_rejected() {
    let t = |p: &str| one("wind_turbine", &format!("cut_out: 25, {p}"), &["v"]);
    fails(
        &t("curve_v: [3, 3, 9], curve_p: [0, 1, 2]"),
        &["curve_v", "increasing"],
    );
    fails(
        &t("curve_v: [3, 2, 9], curve_p: [0, 1, 2]"),
        &["curve_v", "increasing"],
    );
    fails(&t("curve_v: [3, 6, 9], curve_p: [0, 1]"), &["curve_p"]);
    fails(&t("curve_v: [3], curve_p: [1]"), &["curve_v", "2 points"]);
    fails(
        &t("curve_v: [3, 6], curve_p: [0, -0.1]"),
        &["curve_p", "negative"],
    );
    fails(&t("curve_v: [3, 6]"), &["curve_p"]);
    fails(&t("curve_p: [1, 2]"), &["curve_v"]);
    let co = |c: &str| {
        one(
            "wind_turbine",
            &format!("cut_out: {c}, curve_v: [3, 6], curve_p: [0, 1]"),
            &["v"],
        )
    };
    fails(&co("3"), &["cut_out"]);
    fails(&co("2"), &["cut_out"]);
    passes(&co("3.5"));
    passes(&co("25"));
    // without a table the curve parameters must hang together
    let w = |ci: &str, rs: &str, pr: &str, c: &str| {
        let p = format!("cut_in: {ci}, rated_speed: {rs}, p_rated_mw: {pr}, cut_out: {c}");
        one("wind_turbine", &p, &["v"])
    };
    fails(&w("12", "12", "3", "25"), &["cut_in"]);
    fails(&w("13", "12", "3", "25"), &["cut_in"]);
    fails(&w("3", "25", "3", "25"), &["rated_speed"]);
    fails(&w("3", "26", "3", "25"), &["rated_speed"]);
    fails(&w("3", "12", "0", "25"), &["p_rated_mw"]);
    fails(&w("-1", "12", "3", "25"), &["cut_in", "negative"]);
    passes(&w("0", "12", "3", "25"));
    fails(&w("3", "12", "-1", "25"), &["p_rated_mw"]);
    passes(&w("3", "12", "0.001", "25"));
    for p in ["cut_in", "rated_speed", "p_rated_mw"] {
        let kept = ["cut_in: 3", "rated_speed: 12", "p_rated_mw: 3"]
            .into_iter()
            .filter(|s| !s.starts_with(p))
            .collect::<Vec<_>>()
            .join(", ");
        let y = one("wind_turbine", &format!("{kept}, cut_out: 25"), &["v"]);
        fails(&y, &[p]);
    }
}

#[test]
fn pv_needs_a_positive_kwp_and_battery_a_sane_envelope() {
    fails(&one("pv", "kwp: 0", &["g"]), &["kwp"]);
    fails(&one("pv", "kwp: -5", &["g"]), &["kwp"]);
    passes(&one("pv", "kwp: 0.001", &["g"]));
    let by_name =
        one("pv", "kwp: kw_peak", &["g"]).replace("dt: 0.1", "dt: 0.1\nparams: {kw_peak: 5}");
    passes(&by_name);

    let base =
        |e: &str, d: &str, c: &str| format!("e_mwh: {e}, p_dis_max_mw: {d}, p_chg_max_mw: {c}");
    let bat = |p: &str| {
        one(
            "battery",
            &format!("{}, {p}", base("100", "10", "10")),
            &["p"],
        )
    };
    fails(&one("battery", &base("0", "10", "10"), &["p"]), &["e_mwh"]);
    fails(&one("battery", &base("-1", "10", "10"), &["p"]), &["e_mwh"]);
    fails(
        &one("battery", &base("1", "-1", "10"), &["p"]),
        &["p_dis_max_mw"],
    );
    fails(
        &one("battery", &base("1", "1", "-1"), &["p"]),
        &["p_chg_max_mw"],
    );
    passes(&one("battery", &base("1", "0", "0"), &["p"]));
    fails(&bat("eta_rt: 0"), &["eta_rt"]);
    fails(&bat("eta_rt: 1.01"), &["eta_rt"]);
    passes(&bat("eta_rt: 1"));
    passes(&bat("eta_rt: 0.01"));
    fails(&bat("soc_min: 0.5, soc_max: 0.5"), &["soc_min"]);
    fails(&bat("soc_min: 0.6, soc_max: 0.5"), &["soc_min"]);
    fails(&bat("soc_min: 1"), &["soc_min"]);
    fails(&bat("soc_max: 0"), &["soc_min"]);
    fails(&bat("soc_min: -0.1"), &["soc_min"]);
    fails(&bat("soc_max: 1.1"), &["soc_max"]);
    passes(&bat("soc_min: 0, soc_max: 1"));
    fails(&bat("soc_min: \"0.1 + 0.1\""), &["soc_min"]);
    fails(&bat("soc_max: \"0.9\""), &["soc_max"]);
    let lim = "soc_min: 0.1, soc_max: 0.9";
    passes(&bat(&format!("{lim}, soc_init: 0.1")));
    passes(&bat(&format!("{lim}, soc_init: 0.9")));
    fails(&bat(&format!("{lim}, soc_init: 0.09")), &["soc_init"]);
    fails(&bat(&format!("{lim}, soc_init: 0.91")), &["soc_init"]);
    fails(&bat("soc_init: 1.5"), &["soc_init"]);
    fails(&bat("soc_init: -0.5"), &["soc_init"]);
}

#[test]
fn inverter_checks() {
    let inv = |p: &str, wired: &[&str]| one("inverter", &format!("mbase: 10{p}"), wired);
    // a power source
    fails(&inv("", &[]), &["p_dc", "p_set"]);
    fails(&inv("", &["q_set"]), &["p_dc", "p_set"]);
    passes(&inv("", &["p_dc"]));
    passes(&inv("", &["p_set"]));
    passes(&inv("", &["p_set", "p_hi", "p_lo"]));
    // a DC source with storage limits
    fails(&inv("", &["p_dc", "p_hi"]), &["p_dc", "p_hi"]);
    fails(&inv("", &["p_dc", "p_lo"]), &["p_dc", "p_lo"]);
    passes(&inv("", &["p_dc", "p_set"]));
    // rating and priority
    fails(&one("inverter", "mbase: 0", &["p_set"]), &["mbase"]);
    fails(&one("inverter", "mbase: -1", &["p_set"]), &["mbase"]);
    fails(&inv(", priority: x", &["p_set"]), &["priority"]);
    passes(&inv(", priority: p", &["p_set"]));
    passes(&inv(", priority: q", &["p_set"]));
    // volt-var
    let vv = |v: &str, q: &str| inv(&format!(", vv_v: {v}, vv_q: {q}"), &["p_set"]);
    let (v4, q4) = ("[0.92, 0.98, 1.02, 1.08]", "[0.44, 0, 0, -0.44]");
    passes(&vv(v4, q4));
    fails(&inv(&format!(", vv_v: {v4}"), &["p_set"]), &["vv_q"]);
    fails(&inv(&format!(", vv_q: {q4}"), &["p_set"]), &["vv_v"]);
    fails(&vv("[0.92, 0.98, 1.02]", q4), &["vv_v", "4"]);
    fails(&vv("[0.92, 0.98, 1.02, 1.08, 1.1]", q4), &["vv_v", "4"]);
    fails(&vv(v4, "[0.44, 0, 0]"), &["vv_q", "4"]);
    fails(&vv(v4, "[0.44, 0, 0, -0.44, 0]"), &["vv_q", "4"]);
    fails(&vv("[0.92, 0.98, 0.98, 1.08]", q4), &["vv_v", "increasing"]);
    fails(&vv("[0.92, 1.0, 0.98, 1.08]", q4), &["vv_v", "increasing"]);
    // frequency-watt
    fails(&inv(", fw_k: 0", &["p_set"]), &["fw_k"]);
    fails(&inv(", fw_k: -0.05", &["p_set"]), &["fw_k"]);
    passes(&inv(", fw_k: 0.05, fw_db_hz: 0.036", &["p_set"]));
    fails(&inv(", fw_db_hz: -0.01", &["p_set"]), &["fw_db_hz"]);
    passes(&inv(", fw_db_hz: 0", &["p_set"]));
    // limits and lag
    fails(&inv(", pmin: 2", &["p_set"]), &["pmin", "pmax"]);
    fails(&inv(", pmax: -2", &["p_set"]), &["pmin", "pmax"]);
    fails(
        &inv(", pmax: 0.2, pmin: 0.3", &["p_set"]),
        &["pmin", "pmax"],
    );
    fails(&inv(", qmin: 2", &["p_set"]), &["qmin", "qmax"]);
    fails(&inv(", qmax: -2", &["p_set"]), &["qmin", "qmax"]);
    passes(&inv(
        ", pmax: 0.5, pmin: -0.2, qmax: 0.3, qmin: -0.3",
        &["p_set"],
    ));
    passes(&inv(", pmax: 0, pmin: 0, qmax: 0, qmin: 0", &["p_set"]));
    // each limit alone is checked against the other's default
    passes(&inv(", pmax: 0.5, qmax: 0.5", &["p_set"]));
    passes(&inv(", pmin: -0.5, qmin: -0.5", &["p_set"]));
    fails(&inv(", tg: 0", &["p_set"]), &["tg"]);
    fails(&inv(", tg: -1", &["p_set"]), &["tg"]);
    passes(&inv(", tg: 0.001", &["p_set"]));
    // ramp rates
    fails(&inv(", rrpwr: 0", &["p_set"]), &["rrpwr"]);
    fails(&inv(", rrpwr: -1", &["p_set"]), &["rrpwr"]);
    fails(&inv(", rrpwr_dn: 0", &["p_set"]), &["rrpwr_dn"]);
    fails(&inv(", rrpwr_dn: -1", &["p_set"]), &["rrpwr_dn"]);
    passes(&inv(", rrpwr: 0.5, rrpwr_dn: 0.2", &["p_set"]));
    fails(
        &inv(", rrpwr: \"0.05+0.05\"", &["p_set"]),
        &["rrpwr", "expression"],
    );
    fails(
        &inv(", rrpwr_dn: \"0.05+0.05\"", &["p_set"]),
        &["rrpwr_dn", "expression"],
    );
}

#[test]
fn unchanged_models_still_lower() {
    Model::load(IEEE9).expect("ieee9 loads");
}

// ---- task 2: pv and wind_turbine ----

/// Block `x` of `ty` with `params`, each `(port, value)` driven by a constant; steps once and reads `x.out`.
fn read(ty: &str, params: &str, ins: &[(&str, f64)], out: &str) -> f64 {
    let mut blocks = vec![format!("{{id: x, type: {ty}, params: {{{params}}}}}")];
    let mut wires = vec![];
    for (p, v) in ins {
        blocks.push(format!(
            "{{id: c_{p}, type: constant, params: {{value: {v}}}}}"
        ));
        wires.push(format!("{{from: c_{p}.out, to: x.{p}}}"));
    }
    let y = format!(
        "version: 2\ndt: 0.1\nblocks: [{}]\nwires: [{}]\n",
        blocks.join(", "),
        wires.join(", ")
    );
    let mut m = Model::load(&y).unwrap_or_else(|e| panic!("{e}\n{y}"));
    m.step(0.1);
    m.peek(&format!("x.{out}")).expect("output exists")
}

fn near(a: f64, b: f64, tol: f64) {
    assert!((a - b).abs() <= tol, "{a} vs {b}");
}

fn pv(params: &str, ins: &[(&str, f64)], out: &str) -> f64 {
    read("pv", &format!("kwp: 1000{params}"), ins, out)
}

#[test]
fn pv_matches_the_formula() {
    near(
        pv("", &[("g", 1000.0), ("t_cell", 25.0)], "p_dc"),
        1.0,
        1e-9,
    );
    near(
        pv("", &[("g", 800.0), ("t_cell", 45.0)], "p_dc"),
        0.736,
        1e-9,
    );
    near(
        pv("", &[("g", 800.0), ("t_cell", 45.0)], "p_avail"),
        0.736,
        1e-9,
    );
    // Tcell = 30 + (45 - 20) / 800 * 800 = 55
    let amb = pv("", &[("g", 800.0), ("t_amb", 30.0)], "p_dc");
    near(amb, 0.704, 1e-9);
    // neither temperature: 25 degC; and t_cell wins over t_amb
    near(pv("", &[("g", 500.0)], "p_dc"), 0.5, 1e-9);
    let both = [("g", 800.0), ("t_cell", 45.0), ("t_amb", 0.0)];
    near(pv("", &both, "p_dc"), 0.736, 1e-9);
    // kwp scales, gamma and noct are parameters
    near(read("pv", "kwp: 2000", &[("g", 1000.0)], "p_dc"), 2.0, 1e-9);
    let g = pv(
        ", gamma: -0.005",
        &[("g", 1000.0), ("t_cell", 45.0)],
        "p_dc",
    );
    near(g, 0.9, 1e-9);
    let n = pv(", noct: 50", &[("g", 800.0), ("t_amb", 30.0)], "p_dc");
    near(n, 0.8 * (1.0 - 0.004 * (30.0 + 30.0 - 25.0)), 1e-9);
    assert_eq!(pv("", &[("g", 1.0)], "status"), 1.0);
    assert_eq!(pv("", &[("g", 0.0)], "status"), 0.0);
    assert_eq!(pv("", &[("g", -5.0)], "status"), 0.0);
}

#[test]
fn pv_clamps_at_zero() {
    assert_eq!(pv("", &[("g", -50.0), ("t_cell", 25.0)], "p_dc"), 0.0);
    let hot = pv("", &[("g", 1000.0), ("t_cell", 400.0)], "p_dc");
    assert_eq!(hot, 0.0);
    // a negative factor and negative irradiance must not multiply to a positive
    assert_eq!(pv("", &[("g", -50.0), ("t_cell", 400.0)], "p_dc"), 0.0);
    // status follows irradiance, not output: a cell too hot to produce is still on
    assert_eq!(pv("", &[("g", 1000.0), ("t_cell", 400.0)], "status"), 1.0);
    assert!(pv("", &[("g", 1e12), ("t_cell", 25.0)], "p_dc").is_finite());
}

fn wind(params: &str, v: f64, out: &str) -> f64 {
    read("wind_turbine", params, &[("v", v)], out)
}

#[test]
fn wind_curve_points() {
    let p = "cut_in: 3, rated_speed: 12, p_rated_mw: 3, cut_out: 25";
    for (v, want, on) in [
        (2.0, 0.0, 0.0),
        (3.0, 0.0, 1.0),
        (12.0, 3.0, 1.0),
        (20.0, 3.0, 1.0),
        (24.9, 3.0, 1.0),
        (25.0, 0.0, 0.0),
        (30.0, 0.0, 0.0),
    ] {
        near(wind(p, v, "p_dc"), want, 1e-9);
        near(wind(p, v, "p_avail"), want, 1e-9);
        assert_eq!(wind(p, v, "status"), on, "v {v}");
    }
    near(
        wind(p, 7.5, "p_dc"),
        3.0 * (7.5f64.powi(3) - 27.0) / (1728.0 - 27.0),
        1e-9,
    );
}

#[test]
fn wind_table_reproduces_and_interpolates() {
    let p = "curve_v: [3, 6, 12], curve_p: [0.1, 1, 3], cut_out: 25";
    for (v, want) in [
        (3.0, 0.1),
        (6.0, 1.0),
        (12.0, 3.0),
        (9.0, 2.0),
        (4.5, 0.55),
        (2.0, 0.0),
        (2.99, 0.0),
        (20.0, 3.0),
        (25.0, 0.0),
    ] {
        near(wind(p, v, "p_dc"), want, 1e-9);
        near(wind(p, v, "p_avail"), want, 1e-9);
    }
    assert_eq!(wind(p, 2.0, "status"), 0.0);
    assert_eq!(wind(p, 9.0, "status"), 1.0);
    assert_eq!(wind(p, 25.0, "status"), 0.0);
    // the table wins over the cubic parameters
    let both = format!("{p}, cut_in: 1, rated_speed: 2, p_rated_mw: 50");
    near(wind(&both, 9.0, "p_dc"), 2.0, 1e-9);
}

// ---- task 3: battery ----

const BAT: &str = "e_mwh: 100, p_dis_max_mw: 50, p_chg_max_mw: 50";

/// A battery driven by a constant `p` (MW, discharge positive), dt 1 s, stepped `secs` times; reads `out`.
fn bat(params: &str, p: f64, secs: usize, out: &str) -> f64 {
    bat_dt(params, p, secs, 1.0, out)
}

fn bat_dt(params: &str, p: f64, steps: usize, dt: f64, out: &str) -> f64 {
    let y = format!(
        "version: 2\ndt: {dt}\nblocks: [{{id: x, type: battery, params: {{{params}}}}}, \
         {{id: c, type: constant, params: {{value: {p}}}}}]\nwires: [{{from: c.out, to: x.p}}]\n"
    );
    let mut m = Model::load(&y).unwrap_or_else(|e| panic!("{e}\n{y}"));
    for _ in 0..steps {
        m.step(dt);
    }
    m.peek(&format!("x.{out}")).expect("output exists")
}

#[test]
fn charging_stores_with_the_efficiency() {
    let p = format!("{BAT}, eta_rt: 0.81, soc_init: 0.5");
    near(bat(&p, -10.0, 3600, "soc"), 0.59, 1e-3);
}

#[test]
fn discharging_costs_the_efficiency() {
    let p = format!("{BAT}, eta_rt: 0.81, soc_init: 0.5");
    near(bat(&p, 10.0, 3600, "soc"), 0.5 - 10.0 / 0.9 / 100.0, 1e-3);
}

#[test]
fn limits_stop_charge_and_discharge() {
    let p = format!("{BAT}, soc_init: 0.9, soc_max: 0.95, soc_min: 0.85");
    near(bat(&p, -50.0, 3600, "soc"), 0.95, 1e-9);
    assert_eq!(bat(&p, -50.0, 3600, "p_chg_avail"), 0.0);
    near(bat(&p, 50.0, 3600, "soc"), 0.85, 1e-9);
    assert_eq!(bat(&p, 50.0, 3600, "p_dis_avail"), 0.0);
    assert_eq!(bat(&p, 50.0, 3600, "status"), 1.0, "can still charge");
    assert_eq!(bat(&p, 0.0, 1, "status"), 1.0);
}

#[test]
fn status_is_zero_when_it_can_do_neither() {
    let q = "e_mwh: 100, p_dis_max_mw: 0, p_chg_max_mw: 0";
    assert_eq!(bat(q, 0.0, 1, "status"), 0.0);
}

#[test]
fn availability_never_crosses_a_limit_in_one_step() {
    let p = format!("{BAT}, soc_init: 0.0004, soc_min: 0");
    // 0.0004 * 100 MWh = 0.04 MWh = 144 MWs; at eta_d 0.9487 and dt 1 only ~136 MW is deliverable, capped at 50
    let dis = bat(&p, 0.0, 1, "p_dis_avail");
    near(dis, 50.0, 1e-9);
    let p = format!("{BAT}, soc_init: 0.00001");
    let dis = bat(&p, 0.0, 1, "p_dis_avail");
    near(dis, 0.00001 * 100.0 * 3600.0 * 0.9f64.sqrt(), 1e-6);
    let after = bat(&p, dis, 1, "soc");
    assert!(after.abs() < 1e-9, "{after}");
    let p = format!("{BAT}, soc_init: 0.99999");
    let chg = bat(&p, 0.0, 1, "p_chg_avail");
    near(chg, 0.00001 * 100.0 * 3600.0 / 0.9f64.sqrt(), 1e-6);
    let after = bat(&p, -chg, 1, "soc");
    assert!((after - 1.0).abs() < 1e-9, "{after}");
}

#[test]
fn soc_never_leaves_limits_under_extreme_command() {
    let p = "e_mwh: 0.001, p_dis_max_mw: 1e9, p_chg_max_mw: 1e9, soc_min: 0.1, soc_max: 0.8";
    for cmd in [1e6, -1e6] {
        for out in ["soc", "p_dis_avail", "p_chg_avail"] {
            let v = bat(p, cmd, 5, out);
            assert!(v.is_finite(), "{out} {v}");
            if out == "soc" {
                assert!((0.1..=0.8).contains(&v), "{v}");
            }
        }
    }
}

#[test]
fn defaults() {
    near(bat(BAT, 0.0, 1, "soc"), 0.5, 1e-12);
    // eta_rt 0.9: a charge of 10 MW for 1 h stores 10 * sqrt(0.9) / 100
    near(
        bat(BAT, -10.0, 3600, "soc"),
        0.5 + 0.9f64.sqrt() * 0.1,
        1e-3,
    );
    // soc_min 0, soc_max 1: discharge availability reaches down to empty
    let full = format!("{BAT}, soc_init: 1");
    assert_eq!(bat(&full, 0.0, 1, "p_chg_avail"), 0.0);
    assert_eq!(bat(&full, 0.0, 1, "p_dis_avail"), 50.0);
}

#[test]
fn availability_scales_with_the_step() {
    // 1e-5 of 100 MWh = 3.6 MWs; per spec item 10, p_dis_avail = that * eta_d / dt, so halving dt doubles it
    let p = format!("{BAT}, soc_init: 0.00001");
    let (d1, d05) = (
        bat_dt(&p, 0.0, 1, 1.0, "p_dis_avail"),
        bat_dt(&p, 0.0, 1, 0.5, "p_dis_avail"),
    );
    near(d1, 3.6 * 0.9f64.sqrt(), 1e-9);
    near(d05, 2.0 * d1, 1e-9);
    let p = format!("{BAT}, soc_init: 0.99999");
    let (c1, c05) = (
        bat_dt(&p, 0.0, 1, 1.0, "p_chg_avail"),
        bat_dt(&p, 0.0, 1, 0.5, "p_chg_avail"),
    );
    near(c1, 3.6 / 0.9f64.sqrt(), 1e-9);
    near(c05, 2.0 * c1, 1e-9);
    // one half-second step at that power lands on the limit
    near(bat_dt(&p, -c05, 1, 0.5, "soc"), 1.0, 1e-9);
}

#[test]
fn default_start_is_pulled_inside_the_limits() {
    near(
        bat(&format!("{BAT}, soc_min: 0.6"), 0.0, 1, "soc"),
        0.6,
        1e-12,
    );
    near(
        bat(&format!("{BAT}, soc_max: 0.3"), 0.0, 1, "soc"),
        0.3,
        1e-12,
    );
}

#[test]
fn tiny_literal_limits_lower_and_parse() {
    // `{:?}` prints 1e-7 in exponent form; the expression parser must take it
    let p = format!("{BAT}, soc_init: 0.5, soc_min: 0.0000001, soc_max: 0.9999999");
    near(bat(&p, 0.0, 1, "soc"), 0.5, 1e-12);
    assert!(bat(&p, 0.0, 1, "p_dis_avail") > 0.0);
}

// ---- task 4: inverter core ----

/// Slack bus 1 with a generator, a line to pq bus 2 (a 20 MW load there when `load`), blocks `extra` and wires `wires`.
fn feeder(extra: &str, wires: &str, load: bool) -> String {
    let ld = match load {
        true => "{id: ld, type: load, params: {p_mw: 20, q_mvar: 5}},",
        false => "",
    };
    let lw = if load { "{from: b2.t, to: ld.t}," } else { "" };
    format!(
        "version: 2\ndt: 0.1\nblocks: [\
         {{id: b1, type: bus, params: {{number: 1, type: slack, base_kv: 13.8}}}}, \
         {{id: b2, type: bus, params: {{number: 2, type: pq, base_kv: 13.8}}}}, \
         {{id: g1, type: generator, params: {{pg: 20, pmax: 100, pmin: 0, qmax: 100, qmin: -100, vg: 1.0, h_s: 5}}}}, \
         {{id: ln, type: line, params: {{r: 0.01, x: 0.1, rate: 500}}}}, {ld} {extra}]\n\
         wires: [{{from: b1.t, to: g1.t}}, {{from: b1.t, to: ln.a}}, {{from: ln.b, to: b2.t}}, {lw} {wires}]\n"
    )
}

fn plant(extra: &str, wires: &str, load: bool) -> Model {
    let y = feeder(extra, wires, load);
    Model::load(&y).unwrap_or_else(|e| panic!("{e}\n{y}"))
}

fn run(m: &mut Model, secs: f64) {
    for _ in 0..(secs / 0.1).round() as usize {
        m.step(0.1);
    }
}

/// An inverter `x` on bus 2, each `(port, value)` driven by a constant; run `secs` seconds.
fn inv_plant(params: &str, ins: &[(&str, f64)], load: bool, secs: f64) -> Model {
    let mut blocks = format!("{{id: x, type: inverter, params: {{{params}}}}}");
    let mut wires = "{from: b2.t, to: x.t}".to_string();
    for (p, v) in ins {
        blocks += &format!(", {{id: c_{p}, type: constant, params: {{value: {v}}}}}");
        wires += &format!(", {{from: c_{p}.out, to: x.{p}}}");
    }
    let mut m = plant(&blocks, &wires, load);
    run(&mut m, secs);
    m
}

fn peek(m: &Model, tag: &str) -> f64 {
    m.peek(tag).unwrap_or_else(|| panic!("no tag {tag}"))
}

#[test]
fn negative_load_row_injects() {
    let base = inv_plant("mbase: 20", &[("p_set", 0.0)], true, 10.0);
    let inj = inv_plant("mbase: 20", &[("p_set", 9.0)], true, 10.0);
    near(peek(&inj, "x.p"), 9.0, 1e-3);
    // the slack's generator makes 9 MW less, and the bus voltage is higher
    near(peek(&base, "g1.p") - peek(&inj, "g1.p"), 9.0, 0.1);
    assert!(peek(&inj, "b2.voltage") > peek(&base, "b2.voltage"));
}

#[test]
fn pv_inverter_injects_the_plant() {
    let pv = "{id: pv, type: pv, params: {kwp: 10000}}, {id: g, type: constant, params: {value: 1000}}, \
              {id: tc, type: constant, params: {value: 25}}";
    let w = "{from: g.out, to: pv.g}, {from: tc.out, to: pv.t_cell}, {from: pv.p_dc, to: x.p_dc}, {from: b2.t, to: x.t}";
    let blocks = format!("{pv}, {{id: x, type: inverter, params: {{mbase: 12}}}}");
    let mut m = plant(&blocks, w, true);
    run(&mut m, 10.0);
    for (tag, v) in [("p", 10.0), ("q", 0.0), ("p_avail", 10.0), ("p_curt", 0.0)] {
        near(peek(&m, &format!("x.{tag}")), v, 1e-3);
    }
    let blocks = blocks
        .replace("value: 1000", "value: 800")
        .replace("value: 25", "value: 45");
    let mut m = plant(&blocks, w, true);
    run(&mut m, 10.0);
    near(peek(&m, "x.p"), 7.36, 1e-3);
    near(peek(&m, "x.status"), 1.0, 0.0);
}

#[test]
fn p_set_curtails_a_pv_inverter() {
    let m = inv_plant("mbase: 12", &[("p_dc", 10.0), ("p_set", 6.0)], true, 10.0);
    near(peek(&m, "x.p"), 6.0, 1e-3);
    near(peek(&m, "x.p_avail"), 10.0, 1e-9);
    near(peek(&m, "x.p_curt"), 4.0, 1e-3);
}

#[test]
fn p_set_below_zero_floors_for_dc_source() {
    let m = inv_plant("mbase: 12", &[("p_dc", 10.0), ("p_set", -5.0)], true, 10.0);
    near(peek(&m, "x.p"), 0.0, 1e-9);
    near(peek(&m, "x.p_curt"), 10.0, 1e-9);
}

#[test]
fn p_curt_without_p_dc_is_what_p_set_asked_for_and_did_not_get() {
    let curt =
        |params: &str, ins: &[(&str, f64)]| peek(&inv_plant(params, ins, true, 10.0), "x.p_curt");
    let limits = [("p_hi", 20.0), ("p_lo", -20.0)];
    let battery = |set: f64| curt("mbase: 10", &[limits[0], limits[1], ("p_set", set)]);
    near(battery(0.0), 0.0, 0.0);
    near(battery(-5.0), 0.0, 0.0);
    // cut by the MVA limit
    near(battery(15.0), 5.0, 1e-3);
    // above `p_hi` is not available, so it is not curtailed
    near(
        curt("mbase: 10", &[("p_hi", 4.0), ("p_set", 9.0)]),
        0.0,
        1e-3,
    );
    // without `p_hi` the limit is `pmax * mbase`
    let q_first = "mbase: 10, priority: q";
    near(curt(q_first, &[("p_set", 9.0), ("q_set", 6.0)]), 1.0, 1e-3);
    near(curt("mbase: 10", &[("p_set", 50.0)]), 0.0, 1e-3);
    near(curt("mbase: 10, pmax: 0.5", &[("p_set", 9.0)]), 0.0, 1e-3);
    near(curt("mbase: 10", &[("p_set", -5.0)]), 0.0, 0.0);
}

#[test]
fn p_set_alone_uses_pmax_and_pmin() {
    let p = |set: f64, extra: &[(&str, f64)]| {
        let mut ins = vec![("p_set", set)];
        ins.extend_from_slice(extra);
        peek(&inv_plant("mbase: 10", &ins, true, 10.0), "x.p")
    };
    near(p(50.0, &[]), 10.0, 1e-3);
    near(p(-50.0, &[]), -10.0, 1e-3);
    near(p(9.0, &[("p_hi", 4.0), ("p_lo", -3.0)]), 4.0, 1e-3);
    near(p(-9.0, &[("p_hi", 4.0), ("p_lo", -3.0)]), -3.0, 1e-3);
    let m = inv_plant("mbase: 10", &[("p_set", 9.0), ("p_hi", 4.0)], true, 10.0);
    near(peek(&m, "x.p_avail"), 4.0, 1e-9);
    // pmax and pmin scale the default limits
    let m = inv_plant(
        "mbase: 10, pmax: 0.5, pmin: -0.2",
        &[("p_set", 9.0)],
        true,
        10.0,
    );
    near(peek(&m, "x.p"), 5.0, 1e-3);
    let m = inv_plant(
        "mbase: 10, pmax: 0.5, pmin: -0.2",
        &[("p_set", -9.0)],
        true,
        10.0,
    );
    near(peek(&m, "x.p"), -2.0, 1e-3);
    // no limit wired: nothing available
    near(
        peek(
            &inv_plant("mbase: 10", &[("p_set", 3.0)], true, 1.0),
            "x.p_avail",
        ),
        0.0,
        0.0,
    );
}

#[test]
fn mva_limit_with_each_priority() {
    let go = |prio: &str| {
        inv_plant(
            &format!("mbase: 10{prio}"),
            &[("p_set", 9.0), ("q_set", 6.0)],
            true,
            10.0,
        )
    };
    for (prio, p, q) in [
        ("", 9.0, 19f64.sqrt()),
        (", priority: p", 9.0, 19f64.sqrt()),
        (", priority: q", 8.0, 6.0),
    ] {
        let m = go(prio);
        near(peek(&m, "x.p"), p, 1e-3);
        near(peek(&m, "x.q"), q, 1e-3);
        assert!(peek(&m, "x.p").hypot(peek(&m, "x.q")) <= 10.0 + 1e-6);
    }
    // negative demands clamp the same way
    let m = inv_plant("mbase: 10", &[("p_set", -9.0), ("q_set", -6.0)], true, 10.0);
    near(peek(&m, "x.p"), -9.0, 1e-3);
    near(peek(&m, "x.q"), -19f64.sqrt(), 1e-3);
    let m = inv_plant(
        "mbase: 10, priority: q",
        &[("p_set", -9.0), ("q_set", -6.0)],
        true,
        10.0,
    );
    near(peek(&m, "x.p"), -8.0, 1e-3);
    near(peek(&m, "x.q"), -6.0, 1e-3);
    // a demand beyond mbase on the priority axis is cut to mbase and leaves nothing for the other
    let m = inv_plant("mbase: 10", &[("p_set", 50.0), ("q_set", 6.0)], true, 10.0);
    near(peek(&m, "x.p"), 10.0, 1e-3);
    near(peek(&m, "x.q"), 0.0, 1e-3);
    let m = inv_plant(
        "mbase: 10, priority: q, qmax: 2",
        &[("p_set", 9.0), ("q_set", 50.0)],
        true,
        10.0,
    );
    near(peek(&m, "x.q"), 10.0, 1e-3);
    near(peek(&m, "x.p"), 0.0, 1e-3);
}

#[test]
fn q_is_clamped_to_qmin_qmax() {
    let q = |set: f64, params: &str| {
        peek(
            &inv_plant(
                &format!("mbase: 10{params}"),
                &[("p_set", 0.0), ("q_set", set)],
                true,
                10.0,
            ),
            "x.q",
        )
    };
    near(q(20.0, ", qmax: 0.5"), 5.0, 1e-3);
    near(q(-20.0, ", qmin: -0.3"), -3.0, 1e-3);
    // unclamped by default up to the rating
    near(q(7.0, ""), 7.0, 1e-3);
    near(q(-7.0, ""), -7.0, 1e-3);
}

#[test]
fn lag_follows_tg_and_is_clamped_to_two_steps() {
    let at = |tg: &str, secs: f64| {
        peek(
            &inv_plant(&format!("mbase: 100{tg}"), &[("p_set", 10.0)], true, secs),
            "x.p",
        )
    };
    // a first-order lag reaches 1 - 1/e of the step after one time constant
    let one_tau = 10.0 * (1.0 - (-1.0f64).exp());
    near(at(", tg: 1", 1.0), one_tau, 1e-2);
    // tg below 2*dt (0.2 s) behaves as 0.2 s, so does the default 0.02
    near(at(", tg: 0.001", 0.2), one_tau, 1e-2);
    near(at("", 0.2), one_tau, 1e-2);
    near(at(", tg: 5", 1.0), 10.0 * (1.0 - (-0.2f64).exp()), 1e-2);
}

#[test]
fn dead_bus_reads_zero_and_recovers() {
    let dead = |m: &Model| {
        for t in ["p", "q", "status"] {
            near(peek(m, &format!("x.{t}")), 0.0, 0.0);
            assert!(peek(m, &format!("x.{t}")).is_finite());
        }
    };
    // a DC source: the available power reads as curtailed
    let mut m = inv_plant("mbase: 12", &[("p_dc", 10.0), ("q_set", 2.0)], true, 10.0);
    near(peek(&m, "x.p"), 10.0, 1e-3);
    near(peek(&m, "x.status"), 1.0, 0.0);
    m.apply_writes(&[("branch-1_1-2.active".into(), Value::Binary(false))]);
    run(&mut m, 3.0);
    near(peek(&m, "b2.voltage"), 0.0, 0.0);
    dead(&m);
    near(peek(&m, "x.p_curt"), 10.0, 1e-9);
    near(peek(&m, "x.p_avail"), 10.0, 1e-9);
    m.apply_writes(&[("branch-1_1-2.active".into(), Value::Binary(true))]);
    run(&mut m, 10.0);
    near(peek(&m, "x.p"), 10.0, 1e-3);
    near(peek(&m, "x.status"), 1.0, 0.0);
    // a p_set-only inverter has nothing to curtail
    let mut m = inv_plant("mbase: 12", &[("p_set", 5.0)], true, 5.0);
    m.apply_writes(&[("branch-1_1-2.active".into(), Value::Binary(false))]);
    run(&mut m, 3.0);
    dead(&m);
    near(peek(&m, "x.p_curt"), 0.0, 0.0);
    // enable 0 does the same on a live bus
    let m = inv_plant("mbase: 12", &[("p_dc", 10.0), ("enable", 0.0)], true, 5.0);
    dead(&m);
    near(peek(&m, "x.p_curt"), 10.0, 1e-9);
    assert!(peek(&m, "b2.voltage") > 0.9);
    let m = inv_plant("mbase: 12", &[("p_dc", 10.0), ("enable", 1.0)], true, 10.0);
    near(peek(&m, "x.p"), 10.0, 1e-3);
}

#[test]
fn three_inverters_on_one_bus_add_up() {
    let mut blocks = String::new();
    let mut wires = String::new();
    for (i, p) in [2.0, 3.0, 4.0].iter().enumerate() {
        blocks += &format!("{{id: x{i}, type: inverter, params: {{mbase: 10}}}}, {{id: c{i}, type: constant, params: {{value: {p}}}}},");
        wires += &format!("{{from: b2.t, to: x{i}.t}}, {{from: c{i}.out, to: x{i}.p_set}},");
    }
    let mut base = plant("", "", true);
    let mut m = plant(&blocks, &wires, true);
    run(&mut base, 10.0);
    run(&mut m, 10.0);
    for (i, p) in [2.0, 3.0, 4.0].iter().enumerate() {
        near(peek(&m, &format!("x{i}.p")), *p, 1e-3);
    }
    near(peek(&base, "g1.p") - peek(&m, "g1.p"), 9.0, 0.1);
}

#[test]
fn a_load_block_and_inverters_share_a_bus() {
    let mut m = inv_plant("mbase: 10", &[("p_set", 5.0), ("q_set", 1.0)], true, 10.0);
    // the load block still reads its own 20 MW and 5 Mvar
    near(peek(&m, "ld.p"), 20.0, 1e-9);
    near(peek(&m, "ld.q"), 5.0, 1e-9);
    near(peek(&m, "load-1_bus-2.mw"), 15.0, 1e-3);
    near(peek(&m, "load-1_bus-2.mvar"), 4.0, 1e-3);
    // a wired load drives the base
    let blocks = "{id: x, type: inverter, params: {mbase: 10}}, {id: cs, type: constant, params: {value: 5}}, \
                  {id: cp, type: constant, params: {value: 30}}, {id: cq, type: constant, params: {value: 8}}";
    let w = "{from: b2.t, to: x.t}, {from: cs.out, to: x.p_set}, {from: cp.out, to: ld.p}, {from: cq.out, to: ld.q}";
    let mut m2 = plant(blocks, w, true);
    run(&mut m2, 10.0);
    near(peek(&m2, "ld.p"), 30.0, 1e-9);
    near(peek(&m2, "load-1_bus-2.mw"), 25.0, 1e-3);
    near(peek(&m2, "load-1_bus-2.mvar"), 8.0, 1e-3);
    // a write to the shared tag is refused
    assert!(m2.write_refusal("load-1_bus-2.mw").is_some());
    m.step(0.1);
}

#[test]
fn a_raw_active_write_on_the_bus_load_also_drops_the_inverter() {
    let mut m = inv_plant("mbase: 10", &[("p_set", 5.0)], false, 10.0);
    near(peek(&m, "g1.p"), -5.0, 0.1);
    m.apply_writes(&[("load-1_bus-2.active".into(), Value::Binary(false))]);
    run(&mut m, 3.0);
    near(peek(&m, "g1.p"), 0.0, 0.1);
    near(peek(&m, "x.p"), 5.0, 1e-3);
}

#[test]
fn an_inverter_on_a_bus_with_no_load_block() {
    let m = inv_plant("mbase: 10", &[("p_set", 5.0)], false, 10.0);
    near(peek(&m, "load-1_bus-2.mw"), -5.0, 1e-3);
    assert!(m.write_refusal("load-1_bus-2.mw").is_some());
}

#[test]
fn inverter_on_slack_or_pv_bus_is_rejected() {
    for bus in ["b1", "b3"] {
        let blocks = "{id: x, type: inverter, params: {mbase: 10}}, {id: c, type: constant, params: {value: 1}}, \
                      {id: b3, type: bus, params: {number: 3, type: pv}}, {id: g3, type: generator, params: {pg: 5, pmax: 10, pmin: 0, qmax: 5, qmin: -5, vg: 1}}, \
                      {id: l3, type: line, params: {r: 0.01, x: 0.1}}";
        let w = format!("{{from: {bus}.t, to: x.t}}, {{from: c.out, to: x.p_set}}, {{from: b3.t, to: g3.t}}, {{from: b2.t, to: l3.a}}, {{from: l3.b, to: b3.t}}");
        let y = feeder(blocks, &w, true);
        let e = Model::load(&y).err().expect("rejected");
        assert!(e.contains("block x") && e.contains("pq"), "{e}");
    }
}

#[test]
fn an_island_with_only_an_inverter_stays_dead() {
    let blocks = "{id: x, type: inverter, params: {mbase: 10}}, {id: c, type: constant, params: {value: 5}}, \
                  {id: b3, type: bus, params: {number: 3, type: pq}}, {id: l3, type: line, params: {r: 0.01, x: 0.1}}";
    let w = "{from: b3.t, to: x.t}, {from: c.out, to: x.p_set}, {from: b2.t, to: l3.a}, {from: l3.b, to: b3.t}";
    let mut m = plant(blocks, w, true);
    run(&mut m, 5.0);
    near(peek(&m, "x.p"), 5.0, 1e-3);
    m.apply_writes(&[("branch-1_1-2.active".into(), Value::Binary(false))]);
    run(&mut m, 3.0);
    near(peek(&m, "b3.voltage"), 0.0, 0.0);
    near(peek(&m, "x.p"), 0.0, 0.0);
    near(peek(&m, "x.status"), 0.0, 0.0);
}

#[test]
fn no_inverter_means_identical_tags() {
    // the same diagram with and without an unwired-away inverter publishes the same tags up to the new ones
    let plain = plant("", "", true);
    let tags = |m: &Model| m.tags().map(|t| t.0.to_string()).collect::<Vec<_>>();
    assert!(!tags(&plain).iter().any(|t| t.starts_with("x.")));
    let with = inv_plant("mbase: 10", &[("p_set", 1.0)], true, 0.1);
    let kept: Vec<_> = tags(&with)
        .into_iter()
        .filter(|t| !t.starts_with("x.") && !t.starts_with("c_"))
        .collect();
    assert_eq!(kept, tags(&plain));
}

// ---- grid response: volt-var, frequency-watt, ramp, islands (ibr plan task 5) ----------------------------------------

/// A stiff feeder (line x 1e-4) whose bus 2 sits at the slack voltage `vg`, with inverter `x` on bus 2.
fn stiff(vg: f64, params: &str, ins: &[(&str, f64)], secs: f64) -> Model {
    let mut blocks = format!("{{id: x, type: inverter, params: {{{params}}}}}");
    let mut wires = "{from: b2.t, to: x.t}".to_string();
    for (p, v) in ins {
        blocks += &format!(", {{id: c_{p}, type: constant, params: {{value: {v}}}}}");
        wires += &format!(", {{from: c_{p}.out, to: x.{p}}}");
    }
    let y = feeder(&blocks, &wires, false)
        .replace("r: 0.01, x: 0.1", "r: 0.00001, x: 0.0001")
        .replace("vg: 1.0", &format!("vg: {vg}"));
    let mut m = Model::load(&y).unwrap_or_else(|e| panic!("{e}\n{y}"));
    run(&mut m, secs);
    m
}

const VV: &str = "mbase: 10, vv_v: [0.92, 0.98, 1.02, 1.08], vv_q: [0.44, 0, 0, -0.44]";

#[test]
fn volt_var_points_and_between() {
    let q = |v: f64, p: &str| peek(&stiff(v, p, &[("p_set", 0.0)], 3.0), "x.q");
    for (v, want) in [
        (0.92, 4.4),
        (0.98, 0.0),
        (1.02, 0.0),
        (1.08, -4.4),
        (0.95, 2.2),
        (1.05, -2.2),
        // outside the end points the end value holds
        (0.90, 4.4),
        (1.10, -4.4),
    ] {
        near(q(v, VV), want, 1e-3);
    }
    // off when the curve is absent
    near(q(0.92, "mbase: 10"), 0.0, 1e-3);
}

#[test]
fn volt_var_adds_to_q_set() {
    let m = stiff(0.95, VV, &[("p_set", 0.0), ("q_set", 1.0)], 3.0);
    near(peek(&m, "x.q"), 3.2, 1e-3);
}

/// An over-frequency feeder: `system_frequency` and a unit set point `pset` MW above its share.
fn over(params: &str, ins: &[(&str, f64)], pset: f64) -> Model {
    let mut blocks = format!(
        "{{id: x, type: inverter, params: {{{params}}}}}, {{id: sf, type: system_frequency, params: {{}}}}, \
         {{id: gp, type: constant, params: {{value: {pset}}}}}"
    );
    let mut wires = "{from: b2.t, to: x.t}, {from: gp.out, to: g1.p_set}".to_string();
    for (p, v) in ins {
        blocks += &format!(", {{id: c_{p}, type: constant, params: {{value: {v}}}}}");
        wires += &format!(", {{from: c_{p}.out, to: x.{p}}}");
    }
    let mut m = plant(&blocks, &wires, true);
    run(&mut m, 120.0);
    m
}

#[test]
fn frequency_watt_edge_and_beyond() {
    // 20 MW load, 8 MW from the inverter: the unit at 13 MW is about 1 MW high, so the island runs fast
    let fw = |extra: &str| {
        over(
            &format!("mbase: 20, fw_db_hz: 0.036, fw_k: 0.05{extra}"),
            &[("p_set", 8.0)],
            13.0,
        )
    };
    let m = fw("");
    let hz = peek(&m, "x.hz");
    assert!(hz > 60.2, "{hz}");
    near(hz, peek(&m, "g1.hz"), 1e-9);
    near(
        peek(&m, "x.p"),
        8.0 - 8.0 * (hz - 60.036) / (60.0 * 0.05),
        1e-3,
    );
    // within the deadband nothing changes
    let m = over(
        "mbase: 20, fw_db_hz: 5, fw_k: 0.05",
        &[("p_set", 8.0)],
        13.0,
    );
    near(peek(&m, "x.p"), 8.0, 1e-3);
    // a steep droop floors at 0 for a DC source, at p_lo for a set point alone
    let m = over(
        "mbase: 20, fw_db_hz: 0.036, fw_k: 0.001",
        &[("p_dc", 8.0)],
        40.0,
    );
    near(peek(&m, "x.p"), 0.0, 1e-3);
    let m = over(
        "mbase: 20, fw_db_hz: 0.036, fw_k: 0.001",
        &[("p_set", 8.0), ("p_lo", -3.0)],
        40.0,
    );
    near(peek(&m, "x.p"), -3.0, 1e-3);
    // under frequency: unchanged
    let m = over(
        "mbase: 20, fw_db_hz: 0.036, fw_k: 0.05",
        &[("p_set", 8.0)],
        5.0,
    );
    assert!(peek(&m, "x.hz") < 59.9);
    near(peek(&m, "x.p"), 8.0, 1e-3);
    // a charging (negative) target is left alone even when the island runs fast
    let m = over(
        "mbase: 20, fw_db_hz: 0.036, fw_k: 0.05",
        &[("p_set", -3.0)],
        40.0,
    );
    assert!(peek(&m, "x.hz") > 60.2);
    near(peek(&m, "x.p"), -3.0, 1e-3);
    // no system_frequency block: hz reads 60, so frequency-watt never acts
    let blocks = "{id: x, type: inverter, params: {mbase: 20, fw_db_hz: 0.036, fw_k: 0.05}}, \
                  {id: gp, type: constant, params: {value: 13}}, {id: c, type: constant, params: {value: 8}}";
    let wires = "{from: b2.t, to: x.t}, {from: gp.out, to: g1.p_set}, {from: c.out, to: x.p_set}";
    let mut m = plant(blocks, wires, true);
    run(&mut m, 120.0);
    near(peek(&m, "x.p"), 8.0, 1e-3);
    // no frequency-watt params: off
    let m = over("mbase: 20", &[("p_set", 8.0)], 13.0);
    near(peek(&m, "x.p"), 8.0, 1e-3);
}

#[test]
fn ramp_limits_p_not_just_lags_it() {
    let p = |params: &str, from: f64, to: f64, secs: f64| {
        // the set point steps at t = 0 from `from` (settled first) to `to`
        let blocks = format!(
            "{{id: x, type: inverter, params: {{mbase: 10, tg: 0.2{params}}}}}, {{id: sp, type: input, params: {{tag: sp, default: {from}}}}}"
        );
        let mut m = plant(
            &blocks,
            "{from: b2.t, to: x.t}, {from: sp.out, to: x.p_set}",
            false,
        );
        run(&mut m, 10.0);
        m.apply_writes(&[("sp".into(), Value::Analog(to))]);
        run(&mut m, secs);
        peek(&m, "x.p")
    };
    near(p(", rrpwr: 0.1", 0.0, 9.0, 3.0), 3.0, 1e-2);
    near(p(", rrpwr: 0.1", 0.0, 9.0, 20.0), 9.0, 1e-3);
    // downward: rrpwr_dn 0.5 pu/s = 5 MW/s
    near(p(", rrpwr: 0.1, rrpwr_dn: 0.5", 9.0, 0.0, 1.0), 4.0, 1e-2);
    // no rrpwr: only the lag
    near(p("", 0.0, 9.0, 1.0), 9.0 * (1.0 - (-5.0f64).exp()), 1e-2);
}

#[test]
fn split_island_follows_its_own_hz() {
    let base = IEEE9.replace(
        "\nwires:\n",
        "\n- {id: inv, type: inverter, params: {mbase: 50, fw_db_hz: 0, fw_k: 0.05}}\n- {id: cs, type: constant, params: {value: 20}}\nwires:\n",
    ) + "- {from: bus_8.t, to: inv.t}\n- {from: cs.out, to: inv.p_set}\n";
    let mut m = Model::load(&base).unwrap_or_else(|e| panic!("{e}"));
    for k in 0..300 {
        if k == 10 {
            open_ties(&mut m);
        }
        m.step(m.dt);
    }
    let hz = peek(&m, "inv.hz");
    near(hz, peek(&m, "gen_1.hz"), 1e-9);
    assert!((hz - peek(&m, "gen_3.hz")).abs() > 0.1, "{hz}");
    assert!(hz > 60.0);
    near(
        peek(&m, "inv.p"),
        20.0 * (1.0 - (hz - 60.0) / (60.0 * 0.05)),
        0.05,
    );
}

fn open_ties(m: &mut Model) {
    let w = |b: &str| (format!("{b}.active"), Value::Binary(false));
    m.apply_writes(&[w("branch-1_4-5"), w("branch-1_7-8")]);
}

#[test]
fn an_inverter_without_a_system_frequency_block_reads_60() {
    let m = inv_plant(
        "mbase: 10, fw_db_hz: 0, fw_k: 0.05",
        &[("p_set", 5.0)],
        true,
        3.0,
    );
    near(peek(&m, "x.hz"), 60.0, 0.0);
    near(peek(&m, "x.p"), 5.0, 1e-3);
}

// ---- task 7: data/models/ibr-plant.yaml ----

fn write(m: &mut Model, tag: &str, x: f64) {
    m.apply_writes(&[(tag.into(), Value::Analog(x))]);
}

fn ibr_plant() -> Model {
    let y = std::fs::read_to_string("data/models/ibr-plant.yaml").expect("the example model");
    Model::load(&y).unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn ibr_plant_model_runs() {
    let mut m = ibr_plant();
    // 120 s: 60 s discharging at 2 MW, then 60 s charging at 2 MW
    write(&mut m, "bess.cmd", 2.0);
    run(&mut m, 60.0);
    let soc_dis = peek(&m, "bess.soc");
    assert!(soc_dis < 0.5, "discharge lowers SOC: {soc_dis}");
    write(&mut m, "bess.cmd", -2.0);
    run(&mut m, 60.0);
    assert!(peek(&m, "bess.soc") > soc_dis, "charging raises SOC");
    // g 1000 and 25 degC: the solar farm makes kwp / 1000 = 5 MW; wind at 12 m/s (rated) makes 3 MW
    near(peek(&m, "pv_inv.p"), 5.0, 1e-2);
    near(peek(&m, "pv_inv.p_avail"), 5.0, 1e-2);
    near(peek(&m, "wind_inv.p"), 3.0, 1e-2);
    // 7.5 m/s is on the cubic: 3 * (421.875 - 27) / (1728 - 27) = 0.6964 MW
    write(&mut m, "env.v", 7.5);
    run(&mut m, 10.0);
    near(peek(&m, "wind_inv.p"), 0.6964, 1e-2);
    for (tag, v) in m.snapshot() {
        if let Value::Analog(x) = v {
            assert!(x.is_finite(), "{tag} = {x}");
        }
    }
    assert_eq!(peek(&m, "bus-alert.active"), 0.0);
    for t in ["pv_inv", "wind_inv", "bess_inv"] {
        near(peek(&m, &format!("{t}.status")), 1.0, 0.0);
    }
}

#[test]
fn ibr_plant_curtailment_inputs() {
    let mut m = ibr_plant();
    run(&mut m, 10.0);
    near(peek(&m, "pv_inv.p"), 5.0, 1e-2);
    write(&mut m, "pv.cap", 2.0);
    run(&mut m, 10.0);
    near(peek(&m, "pv_inv.p"), 2.0, 1e-2);
    near(peek(&m, "pv_inv.p_curt"), 3.0, 1e-2);
    // the battery charges, then idles with its P still below 0: nothing is curtailed
    write(&mut m, "bess.cmd", -2.0);
    run(&mut m, 10.0);
    near(peek(&m, "bess_inv.p_curt"), 0.0, 0.0);
    write(&mut m, "bess.cmd", 0.0);
    run(&mut m, 0.1);
    assert!(peek(&m, "bess_inv.p") < -0.001);
    near(peek(&m, "bess_inv.p_curt"), 0.0, 0.0);
    write(&mut m, "wind.en", 0.0);
    run(&mut m, 10.0);
    near(peek(&m, "wind_inv.p"), 0.0, 1e-2);
}
