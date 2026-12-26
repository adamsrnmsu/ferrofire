//! The IEEE 8500-node feeder against the solutions published with it (Solution-Balanced.xls and Solution-unBalanced.xls,
//! https://cmte.ieee.org/pes-testfeeders/resources/). Manual: `make ieee8500-published`. No licence is stated for that data,
//! so it is never committed. The solutions are an OpenDSS run of 2010: they are not independent of the program the network
//! comes from.
//!
//! The network is today's OpenDSS case (tools/dss-export): Master-unbal.dss is the model of data/models/ieee8500.yaml,
//! Master.dss the balanced one. The regulators are set to the taps of the solution's Taps sheet; controls are not run.
use ferrofire::power::feeder::{load_current, read, Class, FeederFile, Network};
use num_complex::Complex64 as C;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// What tests/golden/gen_ieee8500_published.py reads out of the zip.
#[derive(Deserialize, Clone)]
struct Published {
    volts: Vec<(String, f64, f64)>,
    amps: BTreeMap<String, Vec<(f64, f64)>>,
    powers: BTreeMap<String, Vec<(f64, f64)>>,
    taps: Vec<(String, f64)>,
}

fn path(p: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(p)
}

fn published(case: &str) -> Published {
    let p = path(&format!("target/ieee8500-published/{case}.json"));
    let s = std::fs::read_to_string(&p)
        .unwrap_or_else(|e| panic!("{}: {e} (run make ieee8500-published)", p.display()));
    serde_json::from_str(&s).unwrap()
}

fn network(case: &str) -> FeederFile {
    let p = match case {
        "balanced" => "target/ieee8500-published/ieee8500-balanced.feeder.json",
        _ => "target/ieee8500/ieee8500.feeder.json",
    };
    read(&path(p)).unwrap_or_else(|e| panic!("{e} (run make ieee8500-published)"))
}

fn solve(f: &FeederFile, p: &Published) -> Network {
    let mut net = Network::new(f).unwrap();
    assert_eq!(p.taps.len(), f.regulators.len());
    for (i, r) in f.regulators.iter().enumerate() {
        let tap = p.taps.iter().find(|t| t.0 == r.transformer.to_lowercase());
        let tap = tap.unwrap_or_else(|| panic!("no published tap for {}", r.transformer));
        net.set_tap(i, tap.1);
    }
    net.commit().unwrap();
    (0..60).for_each(|_| {
        net.solve_step();
    });
    assert!(net.converged());
    net
}

fn degrees(got: C, want: f64) -> f64 {
    ((got.arg().to_degrees() - want + 180.0).rem_euclid(360.0) - 180.0).abs()
}

/// One column: every difference, and where the worst one is.
#[derive(Default)]
struct Gap {
    all: Vec<f64>,
    worst: (f64, String),
}

impl Gap {
    fn put(&mut self, x: f64, at: &str) {
        assert!(x.is_finite(), "{at}: {x}");
        self.all.push(x);
        if x >= self.worst.0 {
            self.worst = (x, at.into());
        }
    }

    /// The `q` quantile.
    fn at(&self, q: f64) -> f64 {
        let mut v = self.all.clone();
        v.sort_by(f64::total_cmp);
        v[((v.len() - 1) as f64 * q) as usize]
    }
}

const COLS: [&str; 9] = [
    "voltage (pu)",
    "voltage angle (deg)",
    "current (A)",
    "current, of 1 A or more (%)",
    "current angle, of 1 A or more (deg)",
    "terminal power (kW)",
    "terminal power (kvar)",
    "feeder input, kW and kvar",
    "losses (kW)",
];

fn voltages(net: &Network, f: &FeederFile, p: &Published, g: &mut [Gap; 9]) {
    let index: BTreeMap<&str, usize> = (f.nodes.iter().enumerate())
        .map(|(i, n)| (n.as_str(), i))
        .collect();
    let mut seen = 0;
    for (node, mag, ang) in &p.volts {
        // the 2010 case has nodes today's does not: its one-phase switches were written with three phases
        let Some(&i) = index.get(node.as_str()) else {
            continue;
        };
        seen += 1;
        let v = net.voltages()[i];
        g[0].put((v.norm() - mag).abs() / (f.node_kv[i] * 1e3), node);
        if *mag > 1.0 {
            g[1].put(degrees(v, *ang), node);
        }
    }
    // and it lacks only the floating ends of the open switches
    assert_eq!(seen + f.floating.len(), f.nodes.len());
}

/// Currents and powers of every element and load, against the sheets; returns how many were compared.
fn flows(net: &Network, f: &FeederFile, p: &Published, g: &mut [Gap; 9]) -> usize {
    let v = |i: isize| usize::try_from(i).map_or(C::new(0.0, 0.0), |i| net.voltages()[i]);
    // name -> (node, current into the element) of each conductor, terminal-major
    let mut got = BTreeMap::<String, Vec<(isize, C)>>::new();
    for (e, el) in f.elements.iter().enumerate() {
        if !el.enabled {
            continue;
        }
        let n = el.nodes.len();
        let s = |c| net.conductor_scale(e, c);
        let currents = (0..n).map(|c| {
            let mut i: C = (0..n)
                .map(|j| {
                    let y = el.yprim[c * n + j];
                    C::new(y[0], y[1]) * s(c) * s(j) * v(el.nodes[j])
                })
                .sum();
            // the source is a Norton current beside its admittance: into terminal 1, out of terminal 2
            if el.class == Class::Vsource {
                let at = el.nodes[c % (n / 2)];
                let k = f.source.nodes.iter().position(|&x| x as isize == at);
                let inj = f.source.inj[k.unwrap()];
                i -= C::new(inj[0], inj[1]) * if c < n / 2 { 1.0 } else { -1.0 };
            }
            (el.nodes[c], i)
        });
        let class = format!("{:?}", el.class).to_lowercase();
        let name = format!("{class}.{}", el.name.to_lowercase());
        assert!(got.insert(name, currents.collect()).is_none());
    }
    // name -> the pieces, then the node and current their return takes (a piece between two nodes is a load of its own)
    let mut loads = BTreeMap::<String, (Vec<(isize, C)>, isize, C)>::new();
    for l in &f.loads {
        let name = format!("load.{}", l.load.to_lowercase());
        let i = load_current(l, v(l.a) - v(l.b));
        let at = loads.entry(name).or_default();
        assert!(l.b < 0 || at.0.is_empty(), "{}", l.load);
        at.0.push((l.a, i));
        (at.1, at.2) = (l.b, at.2 - i);
    }
    for (name, (mut c, node, i)) in loads {
        c.push((node, i));
        got.insert(name, c);
    }
    // the Powers sheet has every element but the source
    assert_eq!(p.amps.len(), p.powers.len() + 1);
    for name in got.keys() {
        assert!(p.amps.contains_key(name), "{name} is not in the solution");
    }
    let (mut input, mut load) = (C::new(0.0, 0.0), 0.0);
    for (name, amps) in &p.amps {
        let c = got
            .get(name)
            .unwrap_or_else(|| panic!("{name} is not in the network"));
        let terms = p.powers.get(name).map_or(2, Vec::len);
        // a load has one terminal
        let m = c.len() / terms;
        assert!(
            c.len().is_multiple_of(terms) && m <= 4,
            "{name}: {} conductors",
            c.len()
        );
        for t in 0..terms {
            let mut s = C::new(0.0, 0.0);
            for k in 0..m {
                let (node, i) = c[t * m + k];
                // a 2010 one-phase switch has three conductors, two of them beside each other: they add up
                let (mag, ang) = if m == 1 {
                    let sum: C = (amps[4 * t..4 * t + 4].iter())
                        .map(|a| C::from_polar(a.0, a.1.to_radians()))
                        .sum();
                    (sum.norm(), sum.arg().to_degrees())
                } else {
                    amps[4 * t + k]
                };
                let at = format!("{name} {}.{}", t + 1, k + 1);
                g[2].put((i.norm() - mag).abs(), &at);
                if mag >= 1.0 {
                    g[3].put(100.0 * (i.norm() - mag).abs() / mag, &at);
                    g[4].put(degrees(i, ang), &at);
                }
                s += v(node) * i.conj() / 1e3;
            }
            let Some(&(kw, kvar)) = p.powers.get(name).map(|x| &x[t]) else {
                continue;
            };
            let at = format!("{name} {}", t + 1);
            g[5].put((s.re - kw).abs(), &at);
            g[6].put((s.im - kvar).abs(), &at);
            if name == "line.hvmv_sub_connector" && t == 0 {
                input = s;
                g[7].put((s.re - kw).abs().max((s.im - kvar).abs()), name);
            }
            if name.starts_with("load.") {
                load += s.re;
            }
        }
    }
    let published = |prefix: &str| -> f64 {
        (p.powers.iter().filter(|x| x.0.starts_with(prefix)))
            .map(|x| x.1[0].0)
            .sum()
    };
    let want = published("line.hvmv_sub_connector") - published("load.");
    g[8].put((input.re - load - want).abs(), "total");
    p.amps.len()
}

fn gaps(f: &FeederFile, p: &Published) -> ([Gap; 9], usize) {
    let net = solve(f, p);
    let mut g = Default::default();
    voltages(&net, f, p, &mut g);
    let n = flows(&net, f, p, &mut g);
    (g, n)
}

/// 1.2 to 1.6 times the measured worst gap: they pin what docs/bench/results/ieee8500-published-*.md records, they are not
/// an accuracy claim.
const GATES: [(&str, [f64; 9]); 2] = [
    (
        "balanced",
        [1.5e-4, 0.07, 0.1, 0.06, 0.2, 0.6, 0.6, 0.12, 2.5],
    ),
    (
        "unbalanced",
        [2e-4, 0.07, 0.13, 0.06, 0.2, 0.8, 0.8, 0.15, 0.25],
    ),
];

#[test]
#[ignore = "manual: make ieee8500-published"]
fn the_8500_matches_its_published_solutions() {
    let mut md = String::from("| case | quantity | values | median | 99th percentile | worst | worst at |\n|---|---|---|---|---|---|---|\n");
    let mut bad = vec![];
    for (case, gate) in GATES {
        let (f, p) = (network(case), published(case));
        let (g, elements) = gaps(&f, &p);
        for ((col, x), gate) in COLS.iter().zip(&g).zip(gate) {
            md += &format!(
                "| {case} | {col} | {} | {:.2e} | {:.2e} | {:.2e} | `{}` |\n",
                x.all.len(),
                x.at(0.5),
                x.at(0.99),
                x.worst.0,
                x.worst.1
            );
            if x.worst.0 >= gate {
                bad.push(format!("{case}: {col} {:.3e} >= {gate:.1e}", x.worst.0));
            }
        }
        println!(
            "{case}: {} voltages ({} published) and {elements} elements and loads compared",
            f.nodes.len() - f.floating.len(),
            p.volts.len()
        );
        // the comparison can fail: one tap a step off, and the other case's solution
        let mut off = p.clone();
        let tap = off.taps.iter_mut().find(|t| t.0 == "vreg2_a").unwrap();
        tap.1 -= 0.00625;
        let tap = gaps(&f, &off).0[0].worst.0;
        let mut g_other = Default::default();
        let name = if case == "balanced" {
            "unbalanced"
        } else {
            "balanced"
        };
        let other = published(name);
        voltages(&solve(&f, &other), &f, &other, &mut g_other);
        let (cross, worst) = (g_other[0].worst.0, g[0].worst.0);
        println!("{case}: worst voltage {worst:.2e} pu; a tap step off {tap:.2e}; against the {name} solution {cross:.2e}");
        assert!(tap > 2.0 * worst && cross > 2.0 * worst);
    }
    println!("{md}");
    std::fs::write(path("target/ieee8500-published/report.md"), &md).unwrap();
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
