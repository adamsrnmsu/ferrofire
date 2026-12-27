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
    assert_eq!(registry().len(), 58);
    let ibr: Vec<_> = registry().iter().filter(|t| t.group == "ibr").collect();
    assert_eq!(
        ibr.iter().map(|t| t.name).collect::<Vec<_>>(),
        ["pv", "wind_turbine", "battery", "sun", "inverter"]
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
    let inv = params("inverter");
    for p in WECC {
        assert!(inv.contains(&(p, false)), "{p}");
    }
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
    fails(&inv(", uf_k: 0", &["p_set"]), &["uf_k"]);
    passes(&inv(", uf_k: 0.05, uf_db_hz: 0.036", &["p_set"]));
    fails(&inv(", uf_db_hz: -0.01", &["p_set"]), &["uf_db_hz"]);
    passes(&inv(", uf_db_hz: 0", &["p_set"]));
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

/// `olrt` is the time to 90% of a volt-var change; the active power set point does not wait for it.
#[test]
fn olrt_is_the_time_to_90_percent_of_a_volt_var_change() {
    for (olrt, tg) in [(5.0, ""), (10.0, ""), (5.0, ", tg: 0.5")] {
        let at = |secs: f64| {
            let p = format!("{VV}, olrt: {olrt}{tg}");
            let m = stiff(0.92, &p, &[("p_set", 5.0)], secs);
            (peek(&m, "x.q"), peek(&m, "x.p"))
        };
        near(at(olrt).0, 0.9 * 4.4, 0.05);
        assert!(at(olrt / 2.0).0 < 0.75 * 4.4, "{:?}", at(olrt / 2.0));
        near(at(8.0 * olrt).0, 4.4, 1e-3);
        near(at(4.0).1, 5.0, 1e-2);
    }
    // no frequency-watt param, so nothing trails the power target
    let m = stiff(0.92, &format!("{VV}, olrt: 5"), &[("p_set", 5.0)], 1.0);
    assert_eq!((m.peek("x.pgr"), m.peek("x.qgr").is_some()), (None, true));
    // shorter than the diagram can show: two steps, and it still settles
    let m = stiff(0.92, &format!("{VV}, olrt: 0.01"), &[("p_set", 0.0)], 3.0);
    near(peek(&m, "x.q"), 4.4, 1e-3);
}

/// The frequency-watt change trails the frequency by the lag of `olrt` and ends where it does without `olrt`.
#[test]
fn olrt_slows_frequency_watt_and_not_its_end() {
    for (k, unit) in [("fw_k", 14.0), ("uf_k", 10.0)] {
        let blocks = format!(
            "{{id: x, type: inverter, params: {{mbase: 20, {k}: 0.05, olrt: 5}}}}, {{id: sf, type: system_frequency, params: {{}}}}, \
             {{id: gp, type: constant, params: {{value: {unit}}}}}, {{id: sp, type: constant, params: {{value: 8}}}}"
        );
        let wires =
            "{from: b2.t, to: x.t}, {from: gp.out, to: g1.p_set}, {from: sp.out, to: x.p_set}";
        let mut m = plant(&blocks, wires, true);
        // the same lag by hand: 90% in 5 s, less the 0.2 s that `tg` takes
        let tau = 4.8 / 10.0f64.ln();
        let (mut want, mut widest) = (0.0, 0.0f64);
        for _ in 0..1200 {
            let off = peek(&m, "x.hz") - 60.0;
            let full = -off.signum() * 20.0 * (off.abs() - 0.036).max(0.0) / 3.0;
            m.step(m.dt);
            want += (full - want) * (1.0 - (-m.dt / tau).exp());
            near(peek(&m, "x.pgr"), want, 0.05);
            widest = widest.max((full - want).abs());
        }
        assert!(widest > 0.2, "{k}: the lag never showed: {widest}");
        let fast = over(&format!("mbase: 20, {k}: 0.05"), &[("p_set", 8.0)], unit);
        near(peek(&m, "x.p"), peek(&fast, "x.p"), 1e-3);
        assert!((peek(&m, "x.p") - 8.0).abs() > 0.5);
    }
}

#[test]
fn olrt_checks() {
    let x = |p: &str| one("inverter", &format!("mbase: 10{p}"), &["p_set"]);
    fails(&x(", olrt: 5"), &["olrt", "vv_v", "fw_k"]);
    for grid in [
        "vv_v: [0.9, 1, 1.1, 1.2], vv_q: [1, 0, 0, -1]",
        "fw_k: 0.05",
        "uf_db_hz: 0.036",
    ] {
        passes(&x(&format!(", {grid}, olrt: 5")));
        fails(
            &x(&format!(", {grid}, olrt: 0")),
            &["olrt", "greater than 0"],
        );
    }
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
    // 20 MW load, 8 MW from the inverter: the unit at 14 MW is about 2 MW high, so the island runs fast
    let fw = |extra: &str| {
        over(
            &format!("mbase: 20, fw_db_hz: 0.036, fw_k: 0.05{extra}"),
            &[("p_set", 8.0)],
            14.0,
        )
    };
    let m = fw("");
    let hz = peek(&m, "x.hz");
    assert!(hz > 60.2, "{hz}");
    near(hz, peek(&m, "g1.hz"), 1e-9);
    near(
        peek(&m, "x.p"),
        8.0 - 20.0 * (hz - 60.036) / (60.0 * 0.05),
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
    // p_lo above p_hi: the target is p_hi, and the cut never lifts it to p_lo
    let m = over(
        "mbase: 20, fw_db_hz: 0.036, fw_k: 0.05",
        &[("p_set", 8.0), ("p_lo", 5.0), ("p_hi", 2.0)],
        40.0,
    );
    assert!(peek(&m, "x.hz") > 60.2);
    near(peek(&m, "x.p"), 2.0, 1e-3);
    // under frequency: unchanged
    let m = over(
        "mbase: 20, fw_db_hz: 0.036, fw_k: 0.05",
        &[("p_set", 8.0)],
        5.0,
    );
    assert!(peek(&m, "x.hz") < 59.9);
    near(peek(&m, "x.p"), 8.0, 1e-3);
    // a charging (negative) target charges more, by the same share of the rating
    let m = over(
        "mbase: 20, fw_db_hz: 0.036, fw_k: 0.05",
        &[("p_set", -3.0)],
        40.0,
    );
    let hz = peek(&m, "x.hz");
    assert!(hz > 60.2, "{hz}");
    near(
        peek(&m, "x.p"),
        -3.0 - 20.0 * (hz - 60.036) / (60.0 * 0.05),
        1e-3,
    );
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

/// IEEE 1547-2018 droop is per unit of the rating: the MW cut depends on the frequency and `mbase`, not on the output.
#[test]
fn frequency_watt_scales_by_the_rating_at_partial_output() {
    for (pset, unit) in [(10.0, 11.0), (5.0, 16.0)] {
        // over frequency, from half and from a quarter of the 20 MVA rating
        let m = over("mbase: 20, fw_k: 0.05", &[("p_set", pset)], unit);
        let hz = peek(&m, "x.hz");
        assert!(hz > 60.1, "{hz}");
        near(
            peek(&m, "x.p"),
            pset - 20.0 * (hz - 60.036) / (60.0 * 0.05),
            1e-3,
        );
        // under frequency, the same slope upwards
        let m = over("mbase: 20, uf_k: 0.05", &[("p_set", pset)], unit - 4.0);
        let hz = peek(&m, "x.hz");
        assert!(hz < 59.9, "{hz}");
        near(
            peek(&m, "x.p"),
            pset + 20.0 * (59.964 - hz) / (60.0 * 0.05),
            1e-3,
        );
    }
}

const UF: &str = "mbase: 20, uf_db_hz: 0.036, uf_k: 0.05";

/// The closed form of the under-frequency target from the pre-event `p`, at `mbase` 20.
fn raised(p: f64, hz: f64, db: f64, k: f64) -> f64 {
    p + 20.0 * (60.0 - db - hz) / (60.0 * k)
}

#[test]
fn under_frequency_closed_form() {
    // the unit short of its share by more or less: three frequencies below the edge
    for unit in [14.0, 13.0, 11.0] {
        let m = over(UF, &[("p_set", 5.0)], unit);
        let hz = peek(&m, "x.hz");
        assert!(hz < 59.964, "{hz}");
        near(peek(&m, "x.p"), raised(5.0, hz, 0.036, 0.05), 1e-3);
    }
    // the defaults: either param alone turns it on with the other at 0.036 Hz or 0.05
    for params in ["mbase: 20, uf_db_hz: 0.036", "mbase: 20, uf_k: 0.05"] {
        let m = over(params, &[("p_set", 5.0)], 13.0);
        near(
            peek(&m, "x.p"),
            raised(5.0, peek(&m, "x.hz"), 0.036, 0.05),
            1e-3,
        );
    }
    // inside the deadband nothing changes
    let m = over("mbase: 20, uf_db_hz: 5", &[("p_set", 5.0)], 13.0);
    near(peek(&m, "x.p"), 5.0, 1e-3);
    // the over-frequency response is not turned on by the under-frequency params
    let m = over(UF, &[("p_set", 8.0)], 13.0);
    assert!(peek(&m, "x.hz") > 60.2);
    near(peek(&m, "x.p"), 8.0, 1e-3);
    // both on: each acts on its own side
    let both = "mbase: 20, fw_k: 0.05, uf_k: 0.05";
    let m = over(both, &[("p_set", 5.0)], 13.0);
    near(
        peek(&m, "x.p"),
        raised(5.0, peek(&m, "x.hz"), 0.036, 0.05),
        1e-3,
    );
}

#[test]
fn under_frequency_needs_headroom() {
    // a DC source at its whole p_dc cannot rise; a curtailed one rises, no higher than p_dc
    let m = over(UF, &[("p_dc", 5.0)], 13.0);
    assert!(peek(&m, "x.hz") < 59.9);
    near(peek(&m, "x.p"), 5.0, 1e-3);
    let m = over(UF, &[("p_dc", 9.0), ("p_set", 5.0)], 13.0);
    near(
        peek(&m, "x.p"),
        raised(5.0, peek(&m, "x.hz"), 0.036, 0.05),
        1e-3,
    );
    // the unit far short of its share, so the island stays slow with the inverter at its cap
    let steep = "mbase: 20, uf_k: 0.001";
    let m = over(steep, &[("p_dc", 6.0), ("p_set", 5.0)], 5.0);
    near(peek(&m, "x.p"), 6.0, 1e-3);
    // a set point alone stops at p_hi, else at pmax * mbase, and at the MVA limit
    let m = over(steep, &[("p_set", 5.0), ("p_hi", 7.0)], 5.0);
    near(peek(&m, "x.p"), 7.0, 1e-3);
    let m = over("mbase: 20, pmax: 0.4, uf_k: 0.001", &[("p_set", 5.0)], 5.0);
    near(peek(&m, "x.p"), 8.0, 1e-3);
    let m = over("mbase: 6, pmax: 2, uf_k: 0.001", &[("p_set", 5.0)], 5.0);
    near(peek(&m, "x.p"), 6.0, 1e-3);
    // an idle battery (a target of 0) responds; a DC source with nothing to give cannot
    let m = over(UF, &[("p_set", 0.0)], 13.0);
    near(
        peek(&m, "x.p"),
        raised(0.0, peek(&m, "x.hz"), 0.036, 0.05),
        1e-3,
    );
    let m = over(UF, &[("p_dc", 0.0)], 13.0);
    near(peek(&m, "x.p"), 0.0, 1e-9);
}

#[test]
fn under_frequency_turns_a_charging_battery_around() {
    let run = |k: f64, p_hi: f64| {
        let params = format!("mbase: 20, uf_k: {k}");
        let ins = [("p_set", -3.0), ("p_hi", p_hi), ("p_lo", -5.0)];
        let m = over(&params, &ins, 13.0 - 8.0);
        (peek(&m, "x.p"), peek(&m, "x.hz"))
    };
    // a shallow droop: it still charges, but less
    let (p, hz) = run(2.0, 4.0);
    near(p, raised(-3.0, hz, 0.036, 2.0), 1e-3);
    assert!(p > -3.0 && p < 0.0, "{p}");
    // a steep one: it discharges
    let (p, hz) = run(0.005, 40.0);
    near(p, raised(-3.0, hz, 0.036, 0.005), 1e-3);
    assert!(p > 0.0, "{p}");
    // empty (p_hi 0): it only stops charging
    let (p, _) = run(0.005, 0.0);
    near(p, 0.0, 1e-3);
}

#[test]
fn under_frequency_off_publishes_the_same_tags_and_values() {
    let snap = |params: &str| {
        let m = over(params, &[("p_set", 5.0)], 13.0);
        format!("{:?}", m.snapshot())
    };
    // absent, against present but never reached
    assert_eq!(snap("mbase: 20"), snap("mbase: 20, uf_db_hz: 60"));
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
        20.0 - 50.0 * (hz - 60.0) / (60.0 * 0.05),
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

// ---- hybrid DC bus: data/models/dc-hybrid.yaml ----

/// The shipped hybrid plant at `soc`, `g` W/m2 and `v` m/s with `demand` MW, stepped 20 s. Every step balances:
/// solar + wind + battery = inverter + curtailed, and the battery never takes more than the sources give.
fn hybrid(soc: &str, g: f64, v: f64, demand: f64) -> Model {
    let y = std::fs::read_to_string("data/models/dc-hybrid.yaml").expect("the example model");
    assert!(y.contains("soc_init: 0.5"));
    settle(
        &y.replace("soc_init: 0.5", &format!("soc_init: {soc}")),
        g,
        v,
        demand,
    )
}

fn settle(y: &str, g: f64, v: f64, demand: f64) -> Model {
    let mut m = Model::load(y).unwrap_or_else(|e| panic!("{e}"));
    write(&mut m, "env.g", g);
    write(&mut m, "env.v", v);
    write(&mut m, "plant.demand", demand);
    for _ in 0..200 {
        m.step(0.1);
        let src = peek(&m, "pv.p_dc") + peek(&m, "wind.p_dc");
        let batt = peek(&m, "dc.p_batt");
        near(
            src + batt,
            peek(&m, "plant.p") + peek(&m, "dc.p_curt"),
            1e-9,
        );
        assert!(batt >= -src - 1e-9, "charged from the grid: {batt} {src}");
    }
    m
}

/// `plant.p`, `dc.p_batt` and `dc.p_curt` after the run.
fn flows(m: &Model, want: [f64; 3]) {
    for (tag, w) in ["plant.p", "dc.p_batt", "dc.p_curt"].iter().zip(want) {
        near(peek(m, tag), w, 1e-6);
    }
}

#[test]
fn dc_hybrid_sunny_charges_and_curtails_the_rest() {
    // 8 MW of sources, 4 MW demand: 2 MW into the battery (its rating), 2 MW curtailed
    let m = hybrid("0.5", 1000.0, 12.0, 4.0);
    flows(&m, [4.0, -2.0, 2.0]);
    assert!(peek(&m, "dc.soc") > 0.5);
    // demand above the inverter: it delivers its 6 MVA and the surplus charges
    flows(&hybrid("0.5", 1000.0, 12.0, 20.0), [6.0, -2.0, 0.0]);
}

#[test]
fn dc_hybrid_cloud_discharges_the_shortfall() {
    // 3 MW wind, 0.5 MW solar, 5 MW demand
    let m = hybrid("0.5", 100.0, 12.0, 5.0);
    flows(&m, [5.0, 1.5, 0.0]);
    assert!(peek(&m, "dc.soc") < 0.5);
}

#[test]
fn dc_hybrid_full_battery_curtails_all_surplus() {
    flows(&hybrid("1.0", 1000.0, 12.0, 4.0), [4.0, 0.0, 4.0]);
}

#[test]
fn dc_hybrid_empty_battery_gives_only_the_sources() {
    flows(&hybrid("0.0", 100.0, 12.0, 5.0), [3.5, 0.0, 0.0]);
}

#[test]
fn dc_hybrid_night_runs_on_the_battery() {
    flows(&hybrid("0.5", 0.0, 0.0, 4.0), [2.0, 2.0, 0.0]);
    // and with an empty one nothing flows either way
    flows(&hybrid("0.0", 0.0, 0.0, 4.0), [0.0, 0.0, 0.0]);
}

/// `m` after its sources drop to nothing at step 50 of 100: the drained soc, the soc the published battery power accounts
/// for, and the highest battery power.
fn source_drop(mut m: Model) -> (f64, f64, f64) {
    let eta = 0.9_f64.sqrt();
    let start = peek(&m, "dc.soc");
    let (mut used, mut peak) = (0.0, 0.0_f64);
    for k in 0..100 {
        if k == 50 {
            write(&mut m, "env.g", 0.0);
            write(&mut m, "env.v", 0.0);
        }
        m.step(0.1);
        let p = peek(&m, "dc.p_batt");
        used += if p > 0.0 { p / eta } else { p * eta } * 0.1 / 3600.0 / 10.0;
        peak = peak.max(p);
    }
    (start - peek(&m, "dc.soc"), used, peak)
}

/// AC energy minus source energy (MJ) of an empty battery whose 5 MW of solar goes on and off every second for 60 s.
fn energy_from_nothing(mut m: Model) -> f64 {
    let (mut ac, mut src) = (0.0, 0.0);
    for k in 0..600 {
        let g = if (k / 10) % 2 == 0 { 1000.0 } else { 0.0 };
        write(&mut m, "env.g", g);
        m.step(0.1);
        ac += peek(&m, "plant.p") * 0.1;
        src += peek(&m, "pv.p_dc") * 0.1;
    }
    ac - src
}

#[test]
fn dc_hybrid_source_drop_keeps_the_battery_at_its_rating() {
    // sunny (charging), then the sources drop to nothing at 6 MW demand (discharging)
    let (drained, used, peak) = source_drop(hybrid("0.5", 1000.0, 12.0, 6.0));
    // within a few steps of 2 MW (the integrator is not the plain sum of the published power)
    near(drained, used, 1e-5);
    near(peak, 2.0, 1e-9);
}

#[test]
fn dc_hybrid_empty_battery_gives_no_energy_from_nothing() {
    let e = energy_from_nothing(hybrid("0.0", 1000.0, 0.0, 6.0));
    assert!(e <= 1e-9, "{e} MJ more than the sources gave");
}

/// The default, `dc_limit: lagged`: only the lag brings `p` down, so the inverter gives what the DC side does not have.
#[test]
fn a_lagged_inverter_overdraws_its_dc_side_for_a_moment() {
    let lagged = |soc: &str, v: f64| {
        let y = std::fs::read_to_string("data/models/dc-hybrid.yaml").expect("the example model");
        assert!(y.contains("dc_limit: instant") && y.contains("soc_init: 0.5"));
        let y = y
            .replace("dc_limit: instant", "dc_limit: lagged")
            .replace("soc_init: 0.5", &format!("soc_init: {soc}"));
        settle(&y, 1000.0, v, 6.0)
    };
    let (_, _, peak) = source_drop(lagged("0.5", 12.0));
    near(peak, 4.427, 1e-3);
    near(energy_from_nothing(lagged("0.0", 0.0)), 26.8, 0.05);
}

#[test]
fn a_bad_dc_limit_is_refused() {
    let y = std::fs::read_to_string("data/models/dc-hybrid.yaml").expect("the example model");
    let e = Model::load(&y.replace("dc_limit: instant", "dc_limit: fast"))
        .err()
        .unwrap();
    assert!(e.contains("`fast` (expected lagged | instant)"), "{e}");
    let e = Model::load(&y.replace("  - {from: dc_avail.out, to: inv.p_dc}\n", ""))
        .err()
        .unwrap();
    assert!(
        e.contains("block inv: `dc_limit` needs `p_dc` wired"),
        "{e}"
    );
}

// ---- grid-forming mode (ferrofire-e1m) ------------------------------------------------------------------------------

/// `sf` (a `system_frequency` with no damping) or not, a pv bus 1 and a pq bus 2 over a lossless line, a load of
/// `load` MW on bus 2, plus `extra` blocks and `wires`.
fn micro(sf: bool, load: f64, extra: &str, wires: &str) -> Model {
    let y = micro_yaml(sf, load, extra, wires);
    Model::load(&y).unwrap_or_else(|e| panic!("{e}\n{y}"))
}

fn micro_yaml(sf: bool, load: f64, extra: &str, wires: &str) -> String {
    let sf = match sf {
        true => "{id: sf, type: system_frequency, params: {f0: 60, base_mva: 100, d: 0}},",
        false => "",
    };
    format!(
        "version: 2\ndt: 0.01\nblocks: [{sf}\
         {{id: b1, type: bus, params: {{number: 1, type: pv}}}}, \
         {{id: b2, type: bus, params: {{number: 2, type: pq}}}}, \
         {{id: ln, type: line, params: {{r: 0, x: 0.05}}}}, \
         {{id: ld, type: load, params: {{p_mw: {load}}}}}, {extra}]\n\
         wires: [{{from: b1.t, to: ln.a}}, {{from: ln.b, to: b2.t}}, {{from: b2.t, to: ld.t}}, {wires}]\n"
    )
}

/// A forming inverter `id` on `bus` with a constant `p_set`.
fn former(id: &str, bus: &str, params: &str, p_set: f64) -> (String, String) {
    (
        format!(
            "{{id: {id}, type: inverter, params: {{mode: forming, {params}}}}}, \
             {{id: s_{id}, type: constant, params: {{value: {p_set}}}}}"
        ),
        format!("{{from: {bus}.t, to: {id}.t}}, {{from: s_{id}.out, to: {id}.p_set}}"),
    )
}

fn steps(m: &mut Model, secs: f64) {
    for _ in 0..(secs / m.dt).round() as usize {
        m.step(m.dt);
    }
}

#[test]
fn virtual_inertia_sets_the_rocof() {
    // droop 1e9: the set point stays 5 MW, so dP = 5 MW on S = 20 MVA with H = 5 s: -5 * 60 / (2 * 5 * 20) Hz/s
    let (b, w) = former("x", "b1", "mbase: 20, h_v: 5, droop: 1.0e9", 5.0);
    let mut m = micro(true, 10.0, &b, &w);
    steps(&mut m, 1.0);
    let f1 = peek(&m, "x.hz");
    steps(&mut m, 1.0);
    near(peek(&m, "x.hz") - f1, -1.5, 1e-6);
    near(f1, 58.5, 0.02);
    near(peek(&m, "x.p"), 10.0, 1e-6);
    near(peek(&m, "sf.hz"), peek(&m, "x.hz"), 1e-12);
}

/// Formers `x` (10 MVA, bus 1) and `y` (20 MVA, bus 3) with set points 2 and 4 MW and a 12 MW load on bus 2.
fn two_formers(d: f64) -> Model {
    let (a, wa) = former("x", "b1", "mbase: 10, h_v: 5, droop: 0.05", 2.0);
    let (b, wb) = former("y", "b3", "mbase: 20, h_v: 5, droop: 0.05", 4.0);
    let extra = format!(
        "{a}, {b}, {{id: b3, type: bus, params: {{number: 3, type: pv}}}}, \
         {{id: l2, type: line, params: {{r: 0, x: 0.05}}}}"
    );
    let w = format!("{wa}, {wb}, {{from: b2.t, to: l2.a}}, {{from: l2.b, to: b3.t}}");
    let y = micro_yaml(true, 12.0, &extra, &w).replace("d: 0}", &format!("d: {d}}}"));
    let mut m = Model::load(&y).unwrap_or_else(|e| panic!("{e}\n{y}"));
    steps(&mut m, 30.0);
    m
}

#[test]
fn two_formers_share_a_load_by_rating() {
    let m = two_formers(0.0);
    // 6 MW short of the set points: dw = -6 * 0.05 / (10 + 20), and each gives (mbase / 0.05) * -dw more
    near(peek(&m, "x.hz"), 60.0 * (1.0 - 0.01), 1e-4);
    near(peek(&m, "y.hz"), peek(&m, "x.hz"), 1e-6);
    near(peek(&m, "x.p"), 4.0, 1e-3);
    near(peek(&m, "y.p"), 8.0, 1e-3);
}

#[test]
fn with_damping_pm_shares_by_rating_and_the_reference_unit_carries_it() {
    let m = two_formers(1.0);
    // 6 - 600 dw - 12 = 100 dw, so dw = -6 / 700
    let dw = -6.0 / 700.0;
    near(peek(&m, "x.pst"), 2.0 - 200.0 * dw, 1e-3);
    near(peek(&m, "y.pst"), 4.0 - 400.0 * dw, 1e-3);
    near(peek(&m, "y.p"), peek(&m, "y.pst"), 1e-3);
    near(peek(&m, "x.p"), peek(&m, "x.pst") - 100.0 * dw, 1e-3);
}

#[test]
fn short_of_power_the_frequency_falls_without_end() {
    let (b, w) = former("x", "b1", "mbase: 20, h_v: 5", 10.0);
    let mut m = micro(true, 30.0, &b, &w);
    steps(&mut m, 4.0);
    let f = peek(&m, "x.hz");
    steps(&mut m, 1.0);
    // pm stops at mbase = 20 MW, the load stays 30 MW: -10 * 60 / (2 * 5 * 20) Hz/s, and `p` reads the 30 MW
    near(peek(&m, "x.hz") - f, -3.0, 1e-3);
    near(peek(&m, "x.p"), 30.0, 1e-6);
}

#[test]
fn a_forming_inverter_matches_a_generator_with_a_governor() {
    let (b, w) = former("x", "b1", "mbase: 20, h_v: 5, droop: 0.04, tg: 0.5", 8.0);
    let mut inv = micro(true, 10.0, &b, &w);
    // the same H on the 100 MVA base: 5 * 20 / 100
    let gen = "{id: g, type: generator, params: {pg: 8, pmax: 20, h_s: 1.0}}, \
               {id: gov, type: governor, params: {rating_mw: 20, r: 0.04, tg: 0.5, p_min: -20, p_max: 20}}, \
               {id: s, type: constant, params: {value: 8}}";
    let w = "{from: b1.t, to: g.t}, {from: s.out, to: gov.p_set}, {from: sf.dw, to: gov.dw}, {from: gov.pm, to: g.p_set}";
    let mut gen = micro(true, 10.0, gen, w);
    for _ in 0..500 {
        inv.step(inv.dt);
        gen.step(gen.dt);
        near(peek(&inv, "x.hz"), peek(&gen, "g.hz"), 1e-9);
    }
    near(peek(&inv, "x.hz"), 60.0 * (1.0 - 2.0 * 0.04 / 20.0), 1e-3);
}

#[test]
fn with_no_system_frequency_it_only_holds_the_voltage() {
    let (b, w) = former("x", "b1", "mbase: 20, h_v: 5, v_set: 1.02", 5.0);
    let mut m = micro(false, 10.0, &b, &w);
    steps(&mut m, 1.0);
    near(peek(&m, "b1.voltage"), 1.02, 1e-9);
    near(peek(&m, "x.v"), 1.02, 1e-9);
    near(peek(&m, "x.p"), 10.0, 1e-6);
    near(peek(&m, "x.hz"), 60.0, 0.0);
    assert!(peek(&m, "x.q") > 0.0);
}

/// Grid (slack generator on bus 1), a breaker `br` over the tie to bus 2 (pv), where a battery sits behind a forming
/// inverter, a load, and a line to bus 3 with a following inverter.
fn black_start() -> Model {
    let y = "version: 2\ndt: 0.1\nblocks: [\
        {id: sf, type: system_frequency, params: {f0: 60, base_mva: 100, d: 1}}, \
        {id: b1, type: bus, params: {number: 1, type: slack}}, \
        {id: b2, type: bus, params: {number: 2, type: pv}}, \
        {id: b3, type: bus, params: {number: 3, type: pq}}, \
        {id: tie, type: line, params: {r: 0, x: 0.05}}, \
        {id: ln, type: line, params: {r: 0, x: 0.05}}, \
        {id: br, type: breaker, params: {on: tie}}, \
        {id: g1, type: generator, params: {pg: 8, pmax: 100, h_s: 5}}, \
        {id: ld, type: load, params: {p_mw: 8}}, \
        {id: bat, type: battery, params: {e_mwh: 10, p_dis_max_mw: 15, p_chg_max_mw: 15}}, \
        {id: neg, type: gain, params: {gain: -1}}, \
        {id: x, type: inverter, params: {mode: forming, mbase: 20, h_v: 5}}, \
        {id: f, type: inverter, params: {mbase: 5, fw_db_hz: 0, uf_db_hz: 0}}, \
        {id: cmd, type: constant, params: {value: 0}}, \
        {id: fs, type: constant, params: {value: 2}}, \
        {id: cl, type: input, params: {tag: br.cmd, kind: binary, default: 1}}, \
        {id: en, type: input, params: {tag: bess.en, kind: binary, default: 0}}]\n\
        wires: [{from: b1.t, to: g1.t}, {from: b1.t, to: tie.a}, {from: tie.b, to: b2.t}, \
        {from: b2.t, to: ld.t}, {from: b2.t, to: x.t}, {from: b2.t, to: ln.a}, {from: ln.b, to: b3.t}, \
        {from: b3.t, to: f.t}, {from: fs.out, to: f.p_set}, {from: cl.out, to: br.closed}, \
        {from: cmd.out, to: x.p_set}, {from: en.out, to: x.enable}, {from: bat.p_dis_avail, to: x.p_hi}, \
        {from: bat.p_chg_avail, to: neg.in}, {from: neg.out, to: x.p_lo}, {from: x.p, to: bat.p}]\n";
    Model::load(y).unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn black_start_an_island_then_reclose() {
    let mut m = black_start();
    steps(&mut m, 1.0);
    near(peek(&m, "x.status"), 0.0, 0.0);
    near(peek(&m, "x.p"), 0.0, 0.0);
    write(&mut m, "br.cmd", 0.0);
    steps(&mut m, 1.0);
    near(peek(&m, "b2.voltage"), 0.0, 0.0);
    near(peek(&m, "f.p"), 0.0, 0.0);
    write(&mut m, "bess.en", 1.0);
    let soc = peek(&m, "bat.soc");
    steps(&mut m, 20.0);
    near(peek(&m, "x.status"), 1.0, 0.0);
    near(peek(&m, "b2.voltage"), 1.0, 1e-9);
    // the island's one unit: `pm = -(20 / 0.05) * dw`, and with `d` 1 it settles at `pm - p = d * dw * 100`
    let (hz, p) = (peek(&m, "x.hz"), peek(&m, "x.p"));
    near(peek(&m, "f.hz"), hz, 1e-9);
    assert!(hz < 59.9, "{hz}");
    near(p + peek(&m, "f.p"), 8.0, 1e-3);
    near(hz, 60.0 * (1.0 - p / (20.0 / 0.05 + 100.0)), 1e-3);
    assert!(
        peek(&m, "f.p") > 2.0,
        "the follower's under-frequency response"
    );
    assert!(peek(&m, "bat.soc") < soc);
    assert!(peek(&m, "g1.hz") > 60.0, "the grid side lost its load");
    assert!(peek(&m, "br.sync_slip_hz") > 0.1);
    write(&mut m, "br.cmd", 1.0);
    steps(&mut m, 20.0);
    near(peek(&m, "br.sync_slip_hz"), 0.0, 0.0);
    assert!(peek(&m, "br.close_angle") != 0.0);
    near(peek(&m, "x.hz"), peek(&m, "g1.hz"), 1e-6);
    near(peek(&m, "x.hz"), peek(&m, "sf.hz"), 1e-6);
    // joined: the grid unit holds 8 MW, so the follower's infeed is what lifts the frequency over 60
    let want = 60.0 * (1.0 + peek(&m, "f.p") / 500.0);
    near(peek(&m, "x.hz"), want, 1e-3);
}

#[test]
fn with_no_unit_left_a_forming_diagram_goes_dark() {
    for default in [0, 1] {
        let extra = format!(
            "{{id: x, type: inverter, params: {{mode: forming, mbase: 20, h_v: 5}}}}, \
             {{id: f, type: inverter, params: {{mbase: 5}}}}, \
             {{id: fs, type: constant, params: {{value: 2}}}}, \
             {{id: xs, type: constant, params: {{value: 0}}}}, \
             {{id: en, type: input, params: {{tag: x.en, kind: binary, default: {default}}}}}"
        );
        let w = "{from: b1.t, to: x.t}, {from: b2.t, to: f.t}, {from: fs.out, to: f.p_set}, \
                 {from: en.out, to: x.enable}, \
                 {from: xs.out, to: x.p_set}";
        let mut m = micro(true, 10.0, &extra, w);
        let dark = |m: &Model| {
            for tag in [
                "b1.voltage",
                "b2.voltage",
                "x.p",
                "x.status",
                "f.p",
                "f.status",
            ] {
                near(peek(m, tag), 0.0, 0.0);
            }
        };
        let lit = |m: &Model| {
            near(peek(m, "b2.voltage"), 1.0, 1e-3);
            near(peek(m, "f.p"), 2.0, 1e-6);
            near(peek(m, "x.p"), 8.0, 1e-6);
        };
        steps(&mut m, 1.0);
        match default {
            0 => dark(&m),
            _ => lit(&m),
        }
        write(&mut m, "x.en", 0.0);
        steps(&mut m, 1.0);
        dark(&m);
        write(&mut m, "x.en", 1.0);
        steps(&mut m, 2.0);
        lit(&m);
    }
}

#[test]
fn no_source_takes_a_forming_inverter_out() {
    let dc = |g: f64| {
        let extra = format!(
            "{{id: pv, type: pv, params: {{kwp: 20000}}}}, {{id: g, type: constant, params: {{value: {g}}}}}, \
             {{id: x, type: inverter, params: {{mode: forming, mbase: 20, h_v: 5}}}}, \
             {{id: k, type: generator, params: {{pg: 0, h_s: 5}}}}, \
             {{id: b9, type: bus, params: {{number: 9, type: slack}}}}"
        );
        let w = "{from: g.out, to: pv.g}, {from: pv.p_dc, to: x.p_dc}, {from: b1.t, to: x.t}, {from: b9.t, to: k.t}";
        let mut m = micro(true, 10.0, &extra, w);
        steps(&mut m, 1.0);
        m
    };
    let night = dc(0.0);
    for tag in ["x.status", "x.p", "b1.voltage", "b2.voltage"] {
        near(peek(&night, tag), 0.0, 0.0);
    }
    let day = dc(1000.0);
    near(peek(&day, "x.status"), 1.0, 0.0);
    near(peek(&day, "x.p"), 10.0, 1e-6);
    near(peek(&day, "x.p_avail"), 20.0, 1e-9);
    near(peek(&day, "x.p_curt"), 10.0, 1e-6);
    // the droop moves off the whole of what is available, so the surplus lifts the frequency
    assert!(peek(&day, "x.hz") > 60.0);
}

#[test]
fn an_empty_battery_is_a_source_only_to_charge() {
    let st = |cmd: f64| {
        let (b, w) = former("x", "b1", "mbase: 20, h_v: 5", cmd);
        let extra = format!(
            "{b}, {{id: hi, type: constant, params: {{value: 0}}}}, {{id: lo, type: constant, params: {{value: -5}}}}"
        );
        let w = format!("{w}, {{from: hi.out, to: x.p_hi}}, {{from: lo.out, to: x.p_lo}}");
        let mut m = micro(true, 1.0, &extra, &w);
        steps(&mut m, 0.1);
        peek(&m, "x.status")
    };
    assert_eq!((st(0.0), st(1.0), st(-1.0)), (0.0, 0.0, 1.0));
}

#[test]
fn a_drained_battery_trips_the_former_unless_told_to_charge() {
    let drained = |cmd: f64| {
        let (b, w) = former("x", "b1", "mbase: 20, h_v: 5", cmd);
        let extra = format!(
            "{b}, {{id: bat, type: battery, params: {{e_mwh: 0.01, p_dis_max_mw: 15, p_chg_max_mw: 15}}}}, \
             {{id: neg, type: gain, params: {{gain: -1}}}}, {{id: f, type: inverter, params: {{mbase: 5}}}}, \
             {{id: fs, type: constant, params: {{value: 2}}}}"
        );
        let w = format!(
            "{w}, {{from: b2.t, to: f.t}}, {{from: fs.out, to: f.p_set}}, {{from: bat.p_dis_avail, to: x.p_hi}}, \
             {{from: bat.p_chg_avail, to: neg.in}}, {{from: neg.out, to: x.p_lo}}, {{from: x.p, to: bat.p}}"
        );
        let mut m = micro(true, 8.0, &extra, &w);
        steps(&mut m, 10.0);
        near(peek(&m, "bat.soc"), 0.0, 1e-9);
        m
    };
    let out = drained(0.0);
    near(peek(&out, "x.status"), 0.0, 0.0);
    near(peek(&out, "x.p"), 0.0, 0.0);
    // no unit left in the diagram: the grid is dead, also for the follower
    near(peek(&out, "b1.voltage"), 0.0, 0.0);
    near(peek(&out, "f.p"), 0.0, 0.0);
    let charging = drained(-5.0);
    near(peek(&charging, "x.status"), 1.0, 0.0);
    near(peek(&charging, "x.p"), 6.0, 1e-3);
    assert!(peek(&charging, "x.hz") < 59.0);
}

#[test]
fn a_former_on_the_slack_bus_is_the_balance() {
    let y = feeder(
        "{id: x, type: inverter, params: {mode: forming, mbase: 50, h_v: 5}}, {id: s, type: constant, params: {value: 3}}",
        "{from: b1.t, to: x.t}, {from: s.out, to: x.p_set}",
        true,
    )
    // the forming inverter alone holds the slack bus
    .replace("{id: g1, type: generator", "{id: g1, disabled: true, type: generator");
    let mut m = Model::load(&y).unwrap_or_else(|e| panic!("{e}"));
    run(&mut m, 2.0);
    assert!(peek(&m, "x.p") > 20.0, "{}", peek(&m, "x.p"));
}

#[test]
fn mode_following_is_the_default() {
    let plant = include_str!("../data/models/ibr-plant.yaml");
    let other = plant.replace("params: {mbase:", "params: {mode: following, mbase:");
    assert_ne!(other, plant);
    let (mut a, mut b) = (Model::load(plant).unwrap(), Model::load(&other).unwrap());
    for _ in 0..50 {
        a.step(0.1);
        b.step(0.1);
    }
    assert_eq!(format!("{:?}", a.snapshot()), format!("{:?}", b.snapshot()));
}

#[test]
fn forming_checks() {
    let x = |p: &str| one("inverter", p, &["p_set"]);
    let f = "mbase: 1, mode: forming, h_v: 4";
    passes(&x(f));
    fails(&x("mbase: 1, mode: grid"), &["mode", "following | forming"]);
    fails(&x("mbase: 1, mode: forming"), &["h_v", "required"]);
    for p in ["h_v", "droop", "v_set"] {
        fails(&x(&format!("mbase: 1, {p}: 1")), &[p, "mode: forming"]);
        let zero = f.replace("h_v: 4", "h_v: 0");
        match p {
            "h_v" => fails(&x(&zero), &[p, "greater than 0"]),
            _ => fails(&x(&format!("{f}, {p}: 0")), &[p, "greater than 0"]),
        }
    }
    for p in [
        "priority: p",
        "rrpwr: 1",
        "rrpwr_dn: 1",
        "vv_v: [1, 2, 3, 4]",
        "vv_q: [1, 2, 3, 4]",
        "fw_db_hz: 1",
        "fw_k: 1",
        "uf_db_hz: 1",
        "uf_k: 1",
        "olrt: 5",
        "qmax: 1",
        "qmin: -1",
    ] {
        let name = p.split(':').next().unwrap();
        fails(&x(&format!("{f}, {p}")), &[name, "mode: following"]);
    }
    fails(
        &one(
            "inverter",
            &f.replace("mbase: 1", "mbase: \"1 + 1\""),
            &["p_set"],
        ),
        &["mbase", "number"],
    );
    fails(&one("inverter", f, &["p_set", "q_set"]), &["q_set"]);
    fails(&one("inverter", f, &[]), &["p_dc", "p_set"]);
    let pq = feeder(
        "{id: x, type: inverter, params: {mode: forming, mbase: 5, h_v: 5}}, {id: s, type: constant, params: {value: 3}}",
        "{from: b2.t, to: x.t}, {from: s.out, to: x.p_set}",
        true,
    );
    fails(&pq, &["pq bus b2", "pv or slack"]);
}

#[test]
fn two_units_on_one_bus_keep_their_names_and_share_q_by_rating() {
    let (a, wa) = former("x", "b1", "mbase: 10, h_v: 5", 2.0);
    let (b, wb) = former("y", "b1", "mbase: 30, h_v: 5", 2.0);
    let mut m = micro(false, 10.0, &format!("{a}, {b}"), &format!("{wa}, {wb}"));
    steps(&mut m, 1.0);
    let q = peek(&m, "generator-1_bus-1.mvar") + peek(&m, "generator-2_bus-1.mvar");
    assert!(q > 0.0);
    near(peek(&m, "x.q"), q * 0.25, 1e-9);
    near(peek(&m, "y.q"), q * 0.75, 1e-9);
}

#[test]
fn a_former_beside_the_slack_generator_holds_its_set_point() {
    let y = feeder(
        "{id: x, type: inverter, params: {mode: forming, mbase: 50, h_v: 5}}, {id: s, type: constant, params: {value: 3}}",
        "{from: b1.t, to: x.t}, {from: s.out, to: x.p_set}",
        true,
    );
    let mut m = Model::load(&y).unwrap_or_else(|e| panic!("{e}"));
    run(&mut m, 2.0);
    near(peek(&m, "x.p"), 3.0, 1e-9);
}

// ---- mode: wecc, electrical control and converter (ferrofire-chz) ----------------------------------------------------

/// Every param only `mode: wecc` has.
const WECC: [&str; 24] = [
    "imax", "trv", "tpord", "vdip", "vup", "kqv", "dbd1", "dbd2", "iqh1", "iql1", "vref0", "dpmax",
    "dpmin", "kp", "ki", "kc", "vref", "dbd", "tfltr", "vfrz", "ddn", "dup", "fdbd1", "fdbd2",
];

#[test]
fn wecc_refusals() {
    let inv = |p: &str| one("inverter", &format!("mbase: 10, mode: wecc{p}"), &["p_set"]);
    passes(&inv(""));
    passes(&inv(
        ", priority: q, rrpwr: 0.1, qmax: 0.5, qmin: -0.5, pmax: \"0.5+0.5\"",
    ));
    fails(
        &one("inverter", "mbase: 10, mode: x", &["p_set"]),
        &["mode", "following | forming | wecc"],
    );
    for p in [
        "vv_v: [0.9, 1, 1.1, 1.2]",
        "vv_q: [1, 0, 0, -1]",
        "fw_db_hz: 0.036",
        "fw_k: 0.05",
        "uf_db_hz: 0.036",
        "uf_k: 0.05",
        "olrt: 5",
        "rrpwr_dn: 0.1",
    ] {
        let name = p.split(':').next().unwrap();
        fails(&inv(&format!(", {p}")), &[name, "`mode: following` only"]);
    }
    for p in ["h_v", "droop", "v_set"] {
        fails(&inv(&format!(", {p}: 1")), &[p, "needs `mode: forming`"]);
    }
    for p in WECC {
        for mode in ["", ", mode: following", ", mode: forming, h_v: 4"] {
            fails(
                &one("inverter", &format!("mbase: 10{mode}, {p}: 0"), &["p_set"]),
                &[p, "needs `mode: wecc`"],
            );
        }
        fails(
            &inv(&format!(", {p}: \"0.5+0.5\"")),
            &[p, "must be a number"],
        );
    }
    for p in [
        "priority: q",
        "rrpwr: 1",
        "qmax: 1",
        "qmin: -1",
        "dc_limit: lagged",
    ] {
        let name = p.split(':').next().unwrap();
        fails(
            &one(
                "inverter",
                &format!("mbase: 10, mode: forming, h_v: 4, {p}"),
                &["p_set"],
            ),
            &[name, "`mode: following` or `mode: wecc`"],
        );
    }
    for p in ["qmin", "qmax"] {
        fails(&inv(&format!(", {p}: \"0.1+0.1\"")), &[p, "expression"]);
    }
}

#[test]
fn wecc_ranges() {
    let inv = |p: &str| {
        one(
            "inverter",
            &format!("mbase: 10, mode: wecc, {p}"),
            &["p_set"],
        )
    };
    for p in ["imax", "trv", "tpord", "tfltr"] {
        passes(&inv(&format!("{p}: 0.001")));
        fails(&inv(&format!("{p}: 0")), &[p, "greater than 0"]);
    }
    for p in ["kqv", "kp", "ki", "kc", "dbd", "ddn", "dup"] {
        passes(&inv(&format!("{p}: 0")));
        fails(&inv(&format!("{p}: -0.001")), &[p, "negative"]);
    }
    for p in ["dbd1", "fdbd1", "dpmin"] {
        passes(&inv(&format!("{p}: 0")));
        fails(&inv(&format!("{p}: 0.001")), &[p, "above 0"]);
    }
    for p in ["dbd2", "fdbd2", "dpmax"] {
        passes(&inv(&format!("{p}: 0")));
        fails(&inv(&format!("{p}: -0.001")), &[p, "below 0"]);
    }
    // each limit alone is checked against the other's default
    passes(&inv("vdip: 1.2"));
    fails(&inv("vdip: 1.201"), &["vdip", "vup"]);
    passes(&inv("vup: 0.8"));
    fails(&inv("vup: 0.799"), &["vdip", "vup"]);
    passes(&inv("iql1: 999"));
    fails(&inv("iql1: 999.5"), &["iql1", "iqh1"]);
    passes(&inv("iqh1: -999"));
    fails(&inv("iqh1: -999.5"), &["iql1", "iqh1"]);
}

/// `x` of a `mode: wecc` inverter of 10 MVA on the stiff bus at `vg` after `secs`.
fn wecc(vg: f64, params: &str, ins: &[(&str, f64)], secs: f64) -> Model {
    stiff(vg, &format!("mbase: 10, mode: wecc{params}"), ins, secs)
}

fn pq(m: &Model) -> (f64, f64) {
    (peek(m, "x.p"), peek(m, "x.q"))
}

#[test]
fn wecc_p_set_step_follows_two_lags() {
    // two equal lags of T: P * (1 - (1 + t/T) * exp(-t/T))
    let want = |t: f64, tau: f64| 5.0 * (1.0 - (1.0 + t / tau) * (-t / tau).exp());
    for secs in [1.0, 2.0, 4.0] {
        let m = wecc(1.0, ", tpord: 1, tg: 1", &[("p_set", 5.0)], secs);
        near(peek(&m, "x.p"), want(secs, 1.0), 0.2);
    }
    // the default 0.02 s of tpord, tg and trv is clamped to two steps
    let m = wecc(1.0, "", &[("p_set", 5.0)], 0.4);
    near(peek(&m, "x.p"), want(0.4, 0.2), 0.3);
    let m = wecc(1.0, "", &[("p_set", 5.0)], 5.0);
    near(peek(&m, "x.p"), 5.0, 1e-3);
    for (tag, v) in [
        ("q", 0.0),
        ("status", 1.0),
        ("p_curt", 0.0),
        ("v", 1.0),
        ("hz", 60.0),
    ] {
        near(peek(&m, &format!("x.{tag}")), v, 1e-3);
    }
}

#[test]
fn wecc_current_limit_with_each_priority() {
    let at = |v: f64, params: &str| pq(&wecc(v, params, &[("p_set", 9.0), ("q_set", 6.0)], 8.0));
    let (p, q) = at(1.0, "");
    near(p, 9.0, 1e-2);
    near(q, 19f64.sqrt(), 1e-2);
    let (p, q) = at(1.0, ", priority: q");
    near(p, 8.0, 1e-2);
    near(q, 6.0, 1e-2);
    // the limit is a current: at 0.9 pu the same powers need more of it
    let (p, q) = at(0.9, ", priority: q");
    near(q, 6.0, 1e-2);
    near(p, 0.9 * 10.0 * (1.0 - (6.0f64 / 9.0).powi(2)).sqrt(), 1e-2);
    let (p, q) = at(1.0, ", imax: 0.5");
    near(p, 5.0, 1e-2);
    near(q, 0.0, 1e-2);
    // q_set is clamped to qmin and qmax
    near(at(1.0, ", qmax: 0.2").1, 2.0, 1e-2);
    let low = wecc(1.0, ", qmin: -0.3", &[("p_set", 0.0), ("q_set", -6.0)], 8.0);
    near(peek(&low, "x.q"), -3.0, 1e-2);
}

/// A charging `ip` cut by the Q priority rises back only at `rrpwr`, while `iq` comes at once: the delivered pair is
/// limited too, not only the commands.
#[test]
fn wecc_delivered_pair_stays_inside_imax() {
    let blocks = "{id: x, type: inverter, params: {mbase: 10, mode: wecc, priority: q, rrpwr: 0.1}}, \
                  {id: sp, type: constant, params: {value: -9}}, {id: sq, type: input, params: {tag: sq, default: 0}}";
    let mut m = plant(
        blocks,
        "{from: b2.t, to: x.t}, {from: sp.out, to: x.p_set}, {from: sq.out, to: x.q_set}",
        false,
    );
    run(&mut m, 20.0);
    near(peek(&m, "x.p"), -9.0, 0.1);
    m.apply_writes(&[("sq".into(), Value::Analog(8.0))]);
    for _ in 0..40 {
        m.step(0.1);
        let ((p, q), v) = (pq(&m), peek(&m, "x.v"));
        assert!(p.hypot(q) <= 10.0 * v + 0.01, "{p} {q} {v}");
    }
}

#[test]
fn wecc_dip_injects_and_freezes_the_power_order() {
    // vref0 - vf = 0.2, less the dead band of 0.02
    let m = wecc(1.0, ", vdip: 1.05, vref0: 1.2", &[("p_set", 9.0)], 5.0);
    near(peek(&m, "x.q"), 1.8, 1e-2);
    near(peek(&m, "x.p"), 0.0, 1e-9);
    let q = |params: &str| peek(&wecc(1.0, params, &[("p_set", 9.0)], 5.0), "x.q");
    // no dip, no injection
    near(q(", vref0: 1.2"), 0.0, 1e-9);
    near(q(", vdip: 1.05, vref0: 1.2, kqv: 2"), 3.6, 1e-2);
    near(q(", vdip: 1.05, vref0: 1.2, dbd2: 0.1"), 1.0, 1e-2);
    near(q(", vdip: 1.05, vref0: 1.2, iqh1: 0.1"), 1.0, 1e-2);
    // above vup, below the lower edge of the dead band
    near(q(", vup: 0.95, vref0: 0.8"), -1.8, 1e-2);
    near(q(", vup: 0.95, vref0: 0.8, dbd1: -0.1"), -1.0, 1e-2);
    near(q(", vup: 0.95, vref0: 0.8, iql1: -0.1"), -1.0, 1e-2);
}

/// A dip that starts while `pord` is not 0 holds it, whatever `p_set` does, until the dip clears.
#[test]
fn wecc_dip_holds_a_settled_power_order() {
    let blocks = "{id: x, type: inverter, params: {mbase: 100, mode: wecc, vup: 1.02, kqv: 0}}, \
                  {id: sp, type: input, params: {tag: sp, default: 50}}, \
                  {id: sq, type: input, params: {tag: sq, default: 0}}";
    let mut m = plant(
        blocks,
        "{from: b2.t, to: x.t}, {from: sp.out, to: x.p_set}, {from: sq.out, to: x.q_set}",
        false,
    );
    run(&mut m, 10.0);
    near(peek(&m, "x.pord"), 0.5, 1e-3);
    // 50 Mvar over x = 0.1 lifts the bus above vup
    write(&mut m, "sq", 50.0);
    run(&mut m, 5.0);
    assert!(peek(&m, "x.v") > 1.02, "{}", peek(&m, "x.v"));
    let held = peek(&m, "x.pord");
    // still at the settled order, not decayed
    near(held, 0.5, 1e-2);
    write(&mut m, "sp", 20.0);
    run(&mut m, 5.0);
    near(peek(&m, "x.pord"), held, 1e-9);
    write(&mut m, "sq", 0.0);
    run(&mut m, 10.0);
    near(peek(&m, "x.pord"), 0.2, 1e-3);
}

#[test]
fn wecc_dip_thresholds_default_to_0_8_and_1_2() {
    let q = |v: f64| peek(&wecc(v, ", vref0: 1.0", &[("p_set", 0.0)], 5.0), "x.q");
    // inside [0.8, 1.2] nothing is injected; outside, iq = kqv * (vref0 - v -+ 0.02)
    near(q(0.81), 0.0, 1e-9);
    near(q(1.19), 0.0, 1e-9);
    near(q(0.79), 0.19 * 10.0 * 0.79, 1e-2);
    near(q(1.21), -0.19 * 10.0 * 1.21, 1e-2);
}

#[test]
fn wecc_rate_limits_of_the_power_order() {
    let p = |params: &str, secs: f64| peek(&wecc(1.0, params, &[("p_set", 9.0)], secs), "x.p");
    near(p(", dpmax: 0.1", 3.0), 2.8, 0.15);
    let down = |params: &str| {
        let blocks = format!(
            "{{id: x, type: inverter, params: {{mbase: 10, mode: wecc{params}}}}}, {{id: sp, type: input, params: {{tag: sp, default: 9}}}}"
        );
        let mut m = plant(
            &blocks,
            "{from: b2.t, to: x.t}, {from: sp.out, to: x.p_set}",
            false,
        );
        run(&mut m, 10.0);
        m.apply_writes(&[("sp".into(), Value::Analog(0.0))]);
        run(&mut m, 3.0);
        peek(&m, "x.p") / peek(&m, "x.v")
    };
    near(down(", dpmin: -0.1"), 6.2, 0.15);
    near(down(""), 0.0, 1e-3);
}

#[test]
fn wecc_rrpwr_bounds_the_rise_and_not_the_fall() {
    let blocks = "{id: x, type: inverter, params: {mbase: 10, mode: wecc, rrpwr: 0.1}}, \
                  {id: sp, type: input, params: {tag: sp, default: 0}}, \
                  {id: sq, type: input, params: {tag: sq, default: 0}}";
    let mut m = plant(
        blocks,
        "{from: b2.t, to: x.t}, {from: sp.out, to: x.p_set}, {from: sq.out, to: x.q_set}",
        false,
    );
    run(&mut m, 1.0);
    m.apply_writes(&[("sp".into(), Value::Analog(9.0))]);
    run(&mut m, 4.0);
    // 0.1 pu current per second on 10 MVA
    near(peek(&m, "x.p") / peek(&m, "x.v"), 3.8, 0.25);
    run(&mut m, 30.0);
    near(peek(&m, "x.p"), 9.0, 0.05);
    m.apply_writes(&[("sp".into(), Value::Analog(0.0))]);
    run(&mut m, 2.0);
    near(peek(&m, "x.p"), 0.0, 0.05);
    // the reactive current has no rate limit: at 0.1 pu/s q would be near 2 here
    m.apply_writes(&[("sq".into(), Value::Analog(6.0))]);
    run(&mut m, 2.0);
    near(peek(&m, "x.q"), 6.0, 0.05);
}

#[test]
fn wecc_dead_bus_or_disabled_reads_zero() {
    let zero = |m: &Model| {
        for tag in ["p", "q", "status"] {
            near(peek(m, &format!("x.{tag}")), 0.0, 0.0);
        }
        near(peek(m, "x.p_curt"), 6.0, 0.0);
        // no current builds up behind it
        near(peek(m, "x.ip"), 0.0, 1e-6);
        near(peek(m, "x.iq"), 0.0, 1e-6);
        // the power order is not held: it runs to 0
        near(peek(m, "x.pord"), 0.0, 1e-6);
    };
    let dc = [("p_dc", 6.0), ("q_set", 2.0)];
    let mut dead = wecc(1.0, "", &dc, 5.0);
    near(peek(&dead, "x.p"), 6.0, 1e-2);
    dead.apply_writes(&[("branch-1_1-2.active".into(), Value::Binary(false))]);
    run(&mut dead, 5.0);
    near(peek(&dead, "x.v"), 0.0, 0.0);
    zero(&dead);
    zero(&wecc(
        1.0,
        "",
        &[("p_dc", 6.0), ("q_set", 2.0), ("enable", 0.0)],
        3.0,
    ));
    // `dc_limit: instant` cuts the lagged P to what the DC side has in the same step
    let blocks = "{id: x, type: inverter, params: {mbase: 10, mode: wecc, dc_limit: instant}}, \
                  {id: dc, type: input, params: {tag: dc, default: 6}}";
    let mut m = plant(
        blocks,
        "{from: b2.t, to: x.t}, {from: dc.out, to: x.p_dc}",
        false,
    );
    run(&mut m, 5.0);
    m.apply_writes(&[("dc".into(), Value::Analog(1.0))]);
    m.step(0.1);
    near(peek(&m, "x.p"), 1.0, 1e-9);
}

#[test]
fn wecc_reads_the_frequency_of_its_island() {
    let params = "mbase: 20, mode: wecc";
    let hz = peek(&over(params, &[("p_set", 5.0)], 13.0), "x.hz");
    // the same number as a following inverter on the same grid, away from f0
    let following = peek(&over("mbase: 20", &[("p_set", 5.0)], 13.0), "x.hz");
    near(hz, following, 1e-3);
    assert!((hz - 60.0).abs() > 0.05, "{hz}");
}

// ---- mode: wecc, plant voltage and frequency droop (ferrofire-chz) ----------------------------------------------------

/// `q / mbase` and `x.v` of a plant-controlled `mode: wecc` inverter on the stiff bus at 1 pu.
fn plant_q(params: &str, ins: &[(&str, f64)]) -> (f64, f64) {
    let m = wecc(1.0, params, ins, 30.0);
    (peek(&m, "x.q") / 10.0, peek(&m, "x.v"))
}

#[test]
fn wecc_plant_voltage_droop() {
    let ins = [("p_set", 0.0)];
    // ki 0: q = kp * (vref - v - kc * q)
    let (q, v) = plant_q(", kp: 2, kc: 0.1, vref: 1.05", &ins);
    near(q, 2.0 * (1.05 - v) / 1.2, 1e-4);
    near(q, 0.1 / 1.2, 1e-3);
    // vref defaults to 1.0 and q_set adds to the loop
    near(plant_q(", kp: 2, vref: 1.05", &ins).0, 0.1, 1e-3);
    near(plant_q(", kp: 2", &ins).0, 0.0, 1e-3);
    let set = [("p_set", 0.0), ("q_set", 3.0)];
    near(
        plant_q(", kp: 2, kc: 0.1, vref: 1.05", &set).0,
        0.4 / 1.2,
        1e-3,
    );
    // neither kp nor ki: no plant states, and vref does nothing
    let off = wecc(1.0, ", kc: 0.1, vref: 1.05", &ins, 5.0);
    near(peek(&off, "x.q"), 0.0, 1e-9);
    for tag in ["x.vflt", "x.qflt", "x.qi"] {
        assert!(off.peek(tag).is_none(), "{tag}");
    }
}

#[test]
fn wecc_plant_integral_and_its_limits() {
    let ins = [("p_set", 0.0)];
    // ki 0 has no integral state, so a `qmin` above 0 does not bias Qref
    let m = wecc(1.0, ", kp: 2, ki: 0, qmin: 0.1", &ins, 5.0);
    assert!(m.peek("x.qi").is_none());
    // ki > 0: the error goes to 0, so q = (vref - v) / kc, whatever kp and q_set are
    for params in [", ki: 5", ", kp: 1, ki: 5"] {
        let (q, v) = plant_q(&format!("{params}, kc: 0.1, vref: 1.02"), &ins);
        near(q, (1.02 - v) / 0.1, 1e-3);
        near(q, 0.2, 2e-3);
    }
    let set = [("p_set", 0.0), ("q_set", 6.0)];
    near(plant_q(", ki: 5, kc: 0.1, vref: 1.02", &set).0, 0.2, 2e-3);
    // qmax and qmin bound Qref and the integral
    for (params, lim) in [
        ("vref: 1.05, qmax: 0.3", 0.3),
        ("vref: 0.95, qmin: -0.2", -0.2),
    ] {
        let m = wecc(1.0, &format!(", ki: 5, kc: 0.1, {params}"), &ins, 30.0);
        near(peek(&m, "x.q"), 10.0 * lim, 1e-2);
        near(peek(&m, "x.qi"), lim, 1e-9);
    }
    // the default bounds are -1 and 1
    near(
        peek(&wecc(1.0, ", ki: 5, vref: 1.05", &ins, 30.0), "x.qi"),
        1.0,
        1e-9,
    );
    near(
        peek(&wecc(1.0, ", ki: 5, vref: 0.95", &ins, 30.0), "x.qi"),
        -1.0,
        1e-9,
    );
    // frozen below vfrz (0.8 by default) and while disabled
    let qi = |vg: f64, params: &str, ins: &[(&str, f64)]| {
        peek(&wecc(vg, &format!(", ki: 1{params}"), ins, 5.0), "x.qi")
    };
    near(qi(0.79, "", &ins), 0.0, 1e-9);
    assert!(qi(0.81, "", &ins) > 0.1);
    near(qi(0.9, ", vfrz: 0.95", &ins), 0.0, 1e-9);
    near(qi(0.9, "", &[("p_set", 0.0), ("enable", 0.0)]), 0.0, 1e-9);
}

#[test]
fn wecc_plant_dead_band_and_filter() {
    let ins = [("p_set", 0.0)];
    for vref in [1.03, 0.97] {
        let p = format!(", kp: 2, kc: 0.1, dbd: 0.05, vref: {vref}");
        near(plant_q(&p, &ins).0, 0.0, 1e-9);
    }
    near(plant_q(", ki: 5, dbd: 0.05, vref: 1.03", &ins).0, 0.0, 1e-9);
    // outside, the distance to the edge
    let (q, v) = plant_q(", kp: 2, kc: 0.1, dbd: 0.02, vref: 1.07", &ins);
    near(q, 2.0 * (1.07 - v - 0.02) / 1.2, 1e-4);
    let (q, v) = plant_q(", kp: 2, kc: 0.1, dbd: 0.02, vref: 0.93", &ins);
    near(q, 2.0 * (0.93 - v + 0.02) / 1.2, 1e-4);
    // tfltr slows the measured Q and V, not the voltage itself
    let at = |params: &str| {
        let p = format!(", kp: 2, kc: 1, vref: 1.1{params}");
        peek(&wecc(1.0, &p, &ins, 0.6), "x.qflt")
    };
    assert!(
        at(", tfltr: 5") < 0.5 * at(""),
        "{} {}",
        at(", tfltr: 5"),
        at("")
    );
    // the loop measures the voltage behind tfltr: q_set raises a weak bus, a slow filter has not seen it
    let mut m = plant(
        "{id: x, type: inverter, params: {mbase: 10, mode: wecc, kp: 10, tfltr: 1000}}, \
         {id: sp, type: input, params: {tag: sp, default: 0}}, \
         {id: c0, type: constant, params: {value: 0}}",
        "{from: b2.t, to: x.t}, {from: sp.out, to: x.q_set}, {from: c0.out, to: x.p_set}",
        false,
    );
    run(&mut m, 5.0);
    let (q0, v0) = (peek(&m, "x.q"), peek(&m, "b2.voltage"));
    m.apply_writes(&[("sp".into(), Value::Analog(8.0))]);
    run(&mut m, 5.0);
    let dv = peek(&m, "b2.voltage") - v0;
    assert!(dv > 0.005, "{dv}");
    near(peek(&m, "x.q") - q0, 8.0, 0.1);
}

#[test]
fn wecc_plant_frequency_droop() {
    // 8 MW from a 20 MVA unit; `unit` above its share makes the island fast, below it slow
    let at = |params: &str, unit: f64| {
        let m = over(
            &format!("mbase: 20, mode: wecc{params}"),
            &[("p_set", 8.0), ("p_dc", 12.0)],
            unit,
        );
        (peek(&m, "x.p"), peek(&m, "x.hz"))
    };
    let want = |hz: f64, ddn: f64, dup: f64, db: f64| {
        let ef = (60.0 - hz) / 60.0;
        8.0 + 20.0 * (ddn * (ef + db).min(0.0) + dup * (ef - db).max(0.0))
    };
    let db = ", fdbd1: -0.001, fdbd2: 0.001";
    let (p, hz) = at(&format!(", ddn: 20{db}"), 13.0);
    assert!(hz > 60.06, "{hz}");
    near(p, want(hz, 20.0, 0.0, 0.001), 1e-3);
    assert!(p < 7.9, "{p}");
    // under frequency a curtailed plant rises
    let (p, hz) = at(&format!(", dup: 20{db}"), 11.0);
    assert!(hz < 59.94, "{hz}");
    near(p, want(hz, 0.0, 20.0, 0.001), 1e-3);
    assert!(p > 8.1, "{p}");
    // each gain acts on its own side only; the dead band defaults to 0
    near(at(", dup: 20", 13.0).0, 8.0, 1e-3);
    near(at(", ddn: 20", 11.0).0, 8.0, 1e-3);
    let (p, hz) = at(", ddn: 20, dup: 20", 13.0);
    near(p, want(hz, 20.0, 20.0, 0.0), 1e-3);
    // inside the dead band nothing changes
    for unit in [13.0, 11.0] {
        near(
            at(", ddn: 20, dup: 20, fdbd1: -0.1, fdbd2: 0.1", unit).0,
            8.0,
            1e-3,
        );
    }
    // the DC side and 0 bound it
    near(at(", dup: 2000", 5.0).0, 12.0, 1e-3);
    near(at(", ddn: 2000", 40.0).0, 0.0, 1e-3);
}

// ---- the sun block ----

/// The NREL SPA example (spa_tester.c): 2003-10-17 12:30:30, UTC-7.
const SPA: &str = "lat: 39.742476, lon: -105.1786, day: 290, utc_offset: -7";
const SPA_HOUR: f64 = 12.508333;
const TILTED: &str = ", tilt: 30, azimuth: 170";

fn sun(params: &str, ins: &[(&str, f64)], out: &str) -> f64 {
    read("sun", &format!("{SPA}{params}"), ins, out)
}

fn noon(params: &str, ins: &[(&str, f64)], out: &str) -> f64 {
    let mut all = vec![("hour", SPA_HOUR)];
    all.extend_from_slice(ins);
    sun(params, &all, out)
}

#[test]
fn sun_position_matches_the_spa_example() {
    // SPA: zenith 50.111622, incidence 25.187000 degrees; the NOAA formulas are within 0.5 of both
    let zenith = noon(TILTED, &[], "cos_zenith").acos().to_degrees();
    let aoi = noon(TILTED, &[], "cos_aoi").acos().to_degrees();
    near(zenith, 50.111622, 0.5);
    near(aoi, 25.187000, 0.5);
    near(zenith, 49.79, 0.01);
    near(aoi, 24.96, 0.01);
}

#[test]
fn sun_clear_sky_and_mixed_wiring_on_a_flat_panel() {
    near(noon("", &[], "cos_zenith"), 0.64554, 1e-5);
    near(noon("", &[], "cos_aoi"), 0.64554, 1e-5);
    near(noon("", &[], "dni"), 837.3, 0.05);
    near(noon("", &[], "dhi"), 83.73, 0.005);
    near(noon("", &[], "g"), 624.2, 0.05);
    near(noon("", &[("dni", 800.0)], "dhi"), 80.0, 1e-9);
    near(noon("", &[("dni", 800.0)], "g"), 596.4, 0.05);
    near(noon("", &[("dhi", 100.0)], "dni"), 837.3, 0.05);
    near(noon("", &[("dhi", 100.0)], "g"), 640.5, 0.05);
}

#[test]
fn sun_tilted_panel_follows_the_formula() {
    let wired = [("dni", 800.0), ("dhi", 100.0)];
    let get = |p: &str, out: &str| noon(p, &wired, out);
    let (cz, ci) = (get(TILTED, "cos_zenith"), get(TILTED, "cos_aoi"));
    let cb = 30f64.to_radians().cos();
    for (params, albedo) in [
        (TILTED.to_string(), 0.25),
        (format!("{TILTED}, albedo: 0.6"), 0.6),
    ] {
        let want = 800.0 * ci
            + 100.0 * (1.0 + cb) / 2.0
            + albedo * (800.0 * cz + 100.0) * (1.0 - cb) / 2.0;
        near(get(&params, "g"), want, 1e-9);
    }
    // a wall facing away from the sun gets no beam
    let north = ", tilt: 90, azimuth: 0";
    assert!(get(north, "cos_aoi") < 0.0);
    let want = 50.0 + 0.25 * (800.0 * cz + 100.0) / 2.0;
    near(get(north, "g"), want, 1e-9);
    // a negative wired value reads 0
    let neg = [("dni", -5.0), ("dhi", -5.0)];
    for out in ["g", "dni", "dhi"] {
        assert_eq!(noon(TILTED, &neg, out), 0.0, "{out}");
    }
}

#[test]
fn sun_is_dark_at_night_and_finite_at_the_horizon() {
    let night = [("hour", 0.0)];
    assert!(sun(TILTED, &night, "cos_zenith") < 0.0);
    for out in ["g", "dni", "dhi"] {
        assert_eq!(sun(TILTED, &night, out), 0.0, "{out}");
    }
    let wired = [("hour", 0.0), ("dni", 800.0), ("dhi", 100.0)];
    assert_eq!(sun(TILTED, &wired, "g"), 0.0);
    assert_eq!(sun(TILTED, &wired, "dni"), 800.0);
    assert_eq!(sun(TILTED, &wired, "dhi"), 100.0);
    // through sunrise and sunset, and past the end of the day
    for i in 0..=600 {
        let h = [("hour", f64::from(i) * 0.05)];
        let g = sun(TILTED, &h, "g");
        assert!(g.is_finite() && (0.0..1500.0).contains(&g), "{h:?}: {g}");
        assert!(sun(TILTED, &h, "dni").is_finite(), "{h:?}");
    }
    // the sun on the horizon itself, to the last bits of the hour
    let (mut lo, mut hi) = (0.0, SPA_HOUR);
    for _ in 0..50 {
        let mid = (lo + hi) / 2.0;
        match sun("", &[("hour", mid)], "cos_zenith") > 0.0 {
            true => hi = mid,
            false => lo = mid,
        }
    }
    for h in [lo, hi] {
        let h = [("hour", h)];
        near(sun(TILTED, &h, "g"), 0.0, 1e-6);
        assert_eq!(sun("", &h, "dni"), 0.0);
    }
}

#[test]
fn sun_defaults_are_utc_flat_south_and_albedo_a_quarter() {
    let base = "lat: 39.742476, lon: -105.1786, day: 290";
    let ins = [("hour", SPA_HOUR + 7.0), ("dni", 800.0), ("dhi", 100.0)];
    let get = |p: &str, out: &str| read("sun", &format!("{base}{p}"), &ins, out);
    let full = ", utc_offset: 0, tilt: 0, azimuth: 180, albedo: 0.25";
    for out in ["g", "cos_zenith", "cos_aoi"] {
        assert_eq!(get("", out), get(full, out), "{out}");
    }
    // the same instant in UTC, but for the small shift of the day angle
    near(get("", "cos_zenith"), noon("", &[], "cos_zenith"), 2e-3);
    // the default azimuth and albedo show only on a tilted panel
    let tilted = get(", tilt: 30", "g");
    near(
        get(", tilt: 30, azimuth: 180, albedo: 0.25", "g"),
        tilted,
        1e-9,
    );
}

#[test]
fn a_clock_moves_the_sun_and_the_sun_feeds_a_pv_block() {
    let y = format!(
        "version: 2\ndt: 0.1\nblocks: [{{id: one, type: constant, params: {{value: 1}}}}, \
         {{id: clock, type: integrator, params: {{k: \"1/3600\", init: 8}}}}, \
         {{id: s, type: sun, params: {{{SPA}}}}}, {{id: tc, type: constant, params: {{value: 25}}}}, \
         {{id: pv, type: pv, params: {{kwp: 1000}}}}]\nwires: [{{from: one.out, to: clock.in}}, \
         {{from: clock.out, to: s.hour}}, {{from: s.g, to: pv.g}}, {{from: tc.out, to: pv.t_cell}}]\n"
    );
    let mut m = Model::load(&y).unwrap_or_else(|e| panic!("{e}\n{y}"));
    m.step(0.1);
    let early = peek(&m, "s.g");
    assert!(early > 0.0);
    near(peek(&m, "pv.p_dc"), early / 1000.0, 1e-9);
    run(&mut m, 3600.0);
    let later = peek(&m, "s.g");
    assert!(later > early + 50.0, "{early} {later}");
    near(peek(&m, "pv.p_dc"), later / 1000.0, 1e-9);
}

#[test]
fn bad_sun_params_are_rejected() {
    let with = |k: &str, v: &str| {
        let params: Vec<_> = ["lat", "lon", "day"]
            .iter()
            .filter(|p| **p != k)
            .map(|p| format!("{p}: 1"))
            .chain([format!("{k}: {v}")])
            .collect();
        one("sun", &params.join(", "), &["hour"])
    };
    for (p, lo, hi) in [
        ("lat", -90.0, 90.0),
        ("lon", -180.0, 180.0),
        ("day", 1.0, 366.0),
        ("utc_offset", -14.0, 14.0),
        ("tilt", 0.0, 180.0),
        ("azimuth", 0.0, 360.0),
        ("albedo", 0.0, 1.0),
    ] {
        passes(&with(p, &format!("{lo}")));
        passes(&with(p, &format!("{hi}")));
        fails(&with(p, &format!("{}", lo - 0.5)), &[p]);
        fails(&with(p, &format!("{}", hi + 0.5)), &[p]);
        fails(&with(p, "\"1+1\""), &[p, "number"]);
    }
    fails(&with("day", "1.5"), &["day", "whole"]);
    for p in ["lat", "lon", "day"] {
        let rest: Vec<_> = ["lat", "lon", "day"]
            .iter()
            .filter(|k| **k != p)
            .map(|k| format!("{k}: 1"))
            .collect();
        fails(&one("sun", &rest.join(", "), &["hour"]), &[p]);
    }
    fails(&one("sun", "lat: 1, lon: 1, day: 1", &[]), &["hour"]);
}

// ---- wake (Jensen) ----

const CUBE: &str = "cut_in: 3, rated_speed: 12, p_rated_mw: 3, cut_out: 25";
/// `ct` 0.8, `wake_k` 0.075 (the default), 5 rotor diameters apart.
const ROW: &str = "spacing_m: 500, rotor_m: 100, ct: 0.8";

fn waked(curve: &str, n: u32, v: f64, out: &str) -> f64 {
    wind(&format!("{curve}, upstream: {n}, {ROW}"), v, out)
}

#[test]
fn wake_scales_the_wind_on_the_cubic() {
    // without `upstream` the free wind is used
    let free = 3.0 * (1000.0 - 27.0) / (1728.0 - 27.0);
    near(wind(CUBE, 10.0, "p_dc"), free, 1e-9);
    // deficits 0.180502 and sqrt(0.180502^2 + 0.088446^2) = 0.201006
    for (n, deficit) in [(1, 0.180502), (2, 0.201006)] {
        let v = 10.0 * (1.0 - deficit);
        let want = 3.0 * (f64::powi(v, 3) - 27.0) / (1728.0 - 27.0);
        near(waked(CUBE, n, 10.0, "p_dc"), want, 1e-5);
        near(waked(CUBE, n, 10.0, "p_avail"), want, 1e-5);
    }
    // 0.04: d = (1 - sqrt(0.2)) / 1.4^2 = 0.282034
    let off = format!("{CUBE}, wake_k: 0.04");
    let want = 3.0 * (f64::powi(10.0 * (1.0 - 0.282034), 3) - 27.0) / (1728.0 - 27.0);
    near(waked(&off, 1, 10.0, "p_dc"), want, 1e-5);
}

#[test]
fn wake_moves_cut_in_and_cut_out() {
    // 3.5 m/s is 2.87 m/s at the waked rotor
    assert!(wind(CUBE, 3.5, "p_dc") > 0.0);
    assert_eq!(waked(CUBE, 1, 3.5, "p_dc"), 0.0);
    assert_eq!(waked(CUBE, 1, 3.5, "status"), 0.0);
    // the documented limit: 27 m/s is 22.1 m/s behind one turbine, still under `cut_out`
    near(waked(CUBE, 1, 27.0, "p_dc"), 3.0, 1e-9);
    assert_eq!(waked(CUBE, 1, 27.0, "status"), 1.0);
    // a row this dense leaves no wind, never a negative one
    let dense = format!("{CUBE}, upstream: 50, spacing_m: 1, rotor_m: 100, ct: 0.99");
    assert_eq!(wind(&dense, -100.0, "p_dc"), 0.0);
    assert_eq!(wind(&dense, 20.0, "p_dc"), 0.0);
}

#[test]
fn wake_applies_to_the_table() {
    let t = "curve_v: [3, 6, 12], curve_p: [0.1, 1, 3], cut_out: 25";
    let v = 10.0 * (1.0 - 0.180502);
    near(waked(t, 1, 10.0, "p_dc"), 1.0 + 2.0 * (v - 6.0) / 6.0, 1e-5);
    assert_eq!(waked(t, 1, 3.5, "p_dc"), 0.0);
    assert_eq!(waked(t, 1, 3.5, "status"), 0.0);
}

#[test]
fn bad_wake_params_are_rejected() {
    let w = |p: &str| one("wind_turbine", &format!("{CUBE}, {p}"), &["v"]);
    let row = |k: &str, v: &str| {
        let params: Vec<_> = ["upstream: 1", "spacing_m: 500", "rotor_m: 100", "ct: 0.8"]
            .iter()
            .filter(|p| !p.starts_with(k))
            .map(|p| p.to_string())
            .chain((!v.is_empty()).then(|| format!("{k}: {v}")))
            .collect();
        w(&params.join(", "))
    };
    for p in ["spacing_m: 500", "rotor_m: 100", "ct: 0.8", "wake_k: 0.075"] {
        fails(&w(p), &[p.split(':').next().unwrap(), "upstream"]);
    }
    for k in ["spacing_m", "rotor_m", "ct"] {
        fails(&row(k, ""), &[k, "required"]);
    }
    for v in ["0", "51", "1.5"] {
        fails(&row("upstream", v), &["upstream", "1 to 50"]);
    }
    for k in ["spacing_m", "rotor_m", "wake_k"] {
        fails(&row(k, "0"), &[k, "greater than 0"]);
    }
    for v in ["0", "1"] {
        fails(&row("ct", v), &["ct", "below 1"]);
    }
    fails(&row("ct", "\"0.4+0.4\""), &["ct", "number"]);
    passes(&row("upstream", "1"));
    passes(&row("upstream", "50"));
}
