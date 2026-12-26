//! EPANET Net1 (data/templates/net1) against EPANET's own binary results, tests/golden/epanet/net1.json
//! (tests/golden/gen_net1.py). Hydraulics only; the chlorine of Net1 is left out.
//!
//! The test runs in EPANET's own time: the real tank area, a 1 h clock and EPANET's time steps (explicit Euler, one
//! solve an hour, a step cut where the tank reaches a control level). So it compares the network solve and the
//! controls, not the step size.
use ferrofire::model::diagram::{self, Param};
use ferrofire::model::Model;
use serde_json::Value;

const FT: f64 = 0.3048;
const GPM: f64 = 0.003785411784 / 60.0;
/// The template's tank runs this much faster than the clock (1 h of demand pattern per 10 s).
const SPEED: f64 = 360.0;
const TEMPLATE: &str = include_str!("../data/templates/net1/net1.yaml");

fn golden() -> Value {
    serde_json::from_str(include_str!("golden/epanet/net1.json")).unwrap()
}

/// The template with the real tank area and a real-time clock; `margin` (ft) moves both control levels inwards.
fn unscaled(margin: f64) -> Model {
    let mut d = diagram::parse(TEMPLATE).unwrap();
    for b in &mut d.blocks {
        let mut set = |k: &str, f: &dyn Fn(f64) -> f64| match b.params.get_mut(k) {
            Some(Param::Num(x)) => *x = f(*x),
            _ => panic!("{}: no number `{k}`", b.id),
        };
        match b.id.as_str() {
            "tank" => set("area", &|a| a * SPEED),
            "clock" => set("k", &|k| k / SPEED),
            "on_level" => set("value", &|x| x + margin * FT),
            "off_level" => set("value", &|x| x - margin * FT),
            _ => {}
        }
    }
    Model::load(&diagram::to_yaml(&d)).unwrap()
}

fn peek(m: &Model, tag: &str) -> f64 {
    m.peek(tag).unwrap_or_else(|| panic!("{tag}"))
}

/// Seconds, at most `left`, until the tank reaches the control level it is moving to, as EPANET rounds them.
fn to_control(m: &Model, area: f64, left: f64) -> f64 {
    let level = peek(m, "tank.level");
    let rate = -peek(m, "p110.flow") / area;
    let target = if rate > 0.0 { 140.0 } else { 110.0 } * FT;
    let t = ((target - level) / rate).round();
    if t >= 1.0 && t < left {
        t
    } else {
        left
    }
}

fn node_head(m: &Model, id: &str) -> f64 {
    match id {
        // the reservoir's head is its param and the tank's head is its elevation plus its level
        "9" => 800.0 * FT,
        "2" => 850.0 * FT + peek(m, "tank.level"),
        _ => peek(m, &format!("j{id}.head")),
    }
}

fn link_flow(m: &Model, id: &str) -> f64 {
    match id {
        "9" => peek(m, "pump.flow"),
        _ => peek(m, &format!("p{id}.flow")),
    }
}

/// Worst gap (absolute) and where it is.
#[derive(Default)]
struct Worst(f64, String);
impl Worst {
    fn see(&mut self, gap: f64, at: impl Fn() -> String) {
        if gap.abs() >= self.0 {
            *self = Worst(gap.abs(), at());
        }
    }
}

/// Gates, from what differs by construction, not from the measured gap:
/// - EPANET prints 4-byte floats: 6e-5 ft at 1000 ft of head, 1e-4 gpm at 1900 gpm.
/// - The Hazen-Williams constant is 10.667 here, EPANET's 4.727 converts to 10.66683: 1.6e-5 of each head loss
///   (3e-4 ft on 20 ft) and of each flow (0.03 gpm on 1900 gpm).
/// - EPANET fits the one-point pump curve with an exponent of 1.99998; the pump block has 2: 6e-4 ft.
/// - A control time is a whole second: half a second of tank flow is 0.001 ft.
const HEAD_GATE: f64 = 0.002;
const FLOW_GATE: f64 = 0.03;

#[test]
fn net1_heads_and_flows_match_epanet_over_24_hours() {
    let g = golden();
    assert_eq!(g["format_version"], 20012);
    let ids = |k: &str| -> Vec<String> { serde_json::from_value(g[k].clone()).unwrap() };
    let (nodes, links) = (ids("nodes"), ids("links"));
    let area = std::f64::consts::PI * (50.5 * FT).powi(2) / 4.0;
    // A cut time is a whole second, as in EPANET, so a step can end up to half a second of tank flow (0.001 ft) short
    // of a control level. EPANET still switches there (within one second of flow, 0.002 ft). 0.005 ft covers both.
    let mut m = unscaled(0.005);
    let (mut head, mut flow) = (Worst::default(), Worst::default());
    let periods = g["head"].as_array().unwrap().len();
    assert_eq!(periods, 25);
    let mut on = vec![];
    let mut cuts = vec![];
    for hour in 0..periods {
        if hour > 0 {
            let mut left = 3600.0;
            while left > 0.0 {
                let h = to_control(&m, area, left);
                if h < left {
                    cuts.push(hour as f64 - left / 3600.0 + h / 3600.0);
                }
                m.step(h);
                left -= h;
            }
        }
        for (i, id) in nodes.iter().enumerate() {
            let want = g["head"][hour][i].as_f64().unwrap();
            head.see(node_head(&m, id) / FT - want, || {
                format!("node {id} hour {hour}")
            });
        }
        for (i, id) in links.iter().enumerate() {
            let want = g["flow"][hour][i].as_f64().unwrap();
            flow.see(link_flow(&m, id) / GPM - want, || {
                format!("link {id} hour {hour}")
            });
        }
        let pump = links.iter().position(|l| l == "9").unwrap();
        let open = g["status"][hour][pump].as_i64().unwrap() == 3;
        assert_eq!(peek(&m, "pump.on") != 0.0, open, "pump at hour {hour}");
        on.push(open);
    }
    // the reference switches the pump off and on again
    assert_eq!(on.windows(2).filter(|w| w[0] != w[1]).count(), 2);
    println!("control times (h) {cuts:?}");
    println!("worst head {} ft at {}", head.0, head.1);
    println!("worst flow {} gpm at {}", flow.0, flow.1);
    assert!(head.0 < HEAD_GATE, "head {} ft at {}", head.0, head.1);
    assert!(flow.0 < FLOW_GATE, "flow {} gpm at {}", flow.0, flow.1);
}

/// The template as shipped against the same network with the real tank area and a real-time clock, stepped at the
/// same 36 s of demand pattern: the same levels and the same pump times, so the time scale keeps the tank dynamics.
/// Against EPANET the level differs, because EPANET steps the tank 1 h at a time.
#[test]
fn net1_in_four_minutes_has_the_tank_curve_of_a_real_day() {
    let g = golden();
    let tank = 10;
    let mut shipped = Model::load(&diagram::to_yaml(&diagram::parse(TEMPLATE).unwrap())).unwrap();
    let mut real = unscaled(0.0);
    let (mut gap, mut switched, mut was) = (Worst::default(), vec![], true);
    for step in 1..=2400 {
        shipped.step(0.1);
        real.step(36.0);
        let (level, on) = (peek(&shipped, "tank.level"), peek(&shipped, "pump.on"));
        assert!(
            (level - peek(&real, "tank.level")).abs() < 1e-6,
            "step {step}"
        );
        assert_eq!(on, peek(&real, "pump.on"), "step {step}");
        if (on != 0.0) != was {
            was = on != 0.0;
            switched.push(step as f64 / 100.0);
        }
        if step % 100 == 0 {
            let want = g["head"][step / 100][tank].as_f64().unwrap() - 850.0;
            gap.see(level / FT - want, || format!("hour {}", step / 100));
        }
    }
    println!(
        "switches at hours {switched:?}; level gap to EPANET {} ft at {}",
        gap.0, gap.1
    );
    assert_eq!(switched.len(), 2, "{switched:?}");
    assert!((12.0..13.0).contains(&switched[0]), "off at {switched:?}");
    assert!((22.0..23.0).contains(&switched[1]), "on at {switched:?}");
}
