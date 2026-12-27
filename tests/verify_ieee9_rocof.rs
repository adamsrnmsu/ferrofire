//! IEEE 9-bus RoCoF at t = 0+ against the closed form, with the inertia basis taken from the source (ferrofire-g8j).
//!
//! P. M. Anderson and A. A. Fouad, Power System Control and Stability, Iowa State University Press: the generator data of
//! the nine-bus system (Table 2.1) gives the stored energy at rated speed, 2364, 640 and 301 MW.s. A stored energy has no
//! MVA base. Example 2.6 takes a 100 MVA system base, so H = 23.64, 6.40, 3.01 s are system-base values. On the machine
//! ratings (247.5, 192, 128 MVA) the same energies would be H = 9.55, 3.33, 2.35 s.
//!
//! Swing equation of one island at dw = 0: df/dt = -dP f0 / (2 sum(H_i S_i)), with H_i S_i the stored energy of unit i.
use ferrofire::model::{Model, Value};

const IEEE9: &str = include_str!("../data/models/ieee9.yaml");
const STORED_MW_S: [f64; 3] = [2364.0, 640.0, 301.0];
const F0: f64 = 60.0;
/// The damping of the model's `system_frequency` block.
const D: f64 = 1.0;
const DT: f64 = 1e-3;

fn analog(m: &Model, tag: &str) -> f64 {
    match m.get(tag) {
        Some(Value::Analog(x)) => x,
        v => panic!("{tag}: {v:?}"),
    }
}

fn edit(yaml: String, from: &str, to: &str) -> String {
    assert!(yaml.contains(from), "fixture no longer contains {from:?}");
    yaml.replacen(from, to, 1)
}

fn gen_mw(m: &Model) -> f64 {
    (1..=3)
        .map(|n| analog(m, &format!("generator-1_bus-{n}.mw")))
        .sum()
}

/// `(RoCoF in Hz/s, dP in MW)` over the first step after the bus 5 load goes from 90 to 100 MW. `dP` is the rise in the
/// units' electrical output, so it holds the change in losses.
fn load_step(yaml: String) -> (f64, f64) {
    let mut m = Model::load(&edit(yaml, "dt: 0.1", &format!("dt: {DT}"))).unwrap();
    m.step(DT);
    let (p0, f) = (gen_mw(&m), analog(&m, "freq.df_hz"));
    assert!(f.abs() < 1e-9, "not in balance before the step: {f} Hz");
    m.apply_writes(&[("load-1_bus-5.mw".into(), Value::Analog(100.0))]);
    m.step(DT);
    ((analog(&m, "freq.df_hz") - f) / DT, gen_mw(&m) - p0)
}

fn closed_form(dp: f64) -> f64 {
    -dp * F0 / (2.0 * STORED_MW_S.iter().sum::<f64>())
}

/// The mean slope over one step is below the slope at 0+ by d dt / (4 H) (damping; the governor term is 10x smaller), with
/// H = 33.05 s here. Gate: 1.5x that.
fn gate() -> f64 {
    let h = STORED_MW_S.iter().sum::<f64>() / 100.0;
    1.5 * D * DT / (4.0 * h)
}

#[test]
fn ieee9_rocof_at_0_plus_is_dp_f0_over_twice_the_stored_energy() {
    let (rocof, dp) = load_step(IEEE9.to_string());
    let want = closed_form(dp);
    let err = (rocof / want - 1.0).abs();
    println!(
        "dP {dp} MW, rocof {rocof} Hz/s, closed form {want}, relative error {err:e}, gate {:e}",
        gate()
    );
    assert!(dp > 9.0, "{dp}");
    assert!(err < gate(), "{err}");
}

/// The same check must reject H read on the machine ratings (h_s times rating / 100 on the model's system base).
#[test]
fn ieee9_rocof_check_rejects_h_on_the_machine_base() {
    let y = edit(IEEE9.to_string(), "h_s: 23.64", "h_s: 58.509");
    let y = edit(y, "h_s: 6.4", "h_s: 12.288");
    let y = edit(y, "h_s: 3.01", "h_s: 3.8528");
    let (rocof, dp) = load_step(y);
    let err = (rocof / closed_form(dp) - 1.0).abs();
    println!("machine-base H: rocof {rocof} Hz/s, relative error {err}");
    assert!(err > 0.5, "{err}");
}
