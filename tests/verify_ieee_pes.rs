//! The IEEE 13, 34 and 123 node feeders against the solutions IEEE PES published (radial flow summaries of 24 June 2004,
//! https://cmte.ieee.org/pes-testfeeders/resources/). Manual: `make ieee-pes`. IEEE states no licence for that data, so it is
//! never committed; the tests that need none of it run in `make test`.
//!
//! The network is OpenDSS's (tests/fixtures/feeder, load model 1). The tests give each load back its published kind (constant
//! power, current or impedance) through the regions of the solver's load model, set the published taps, and compare the published
//! voltages, branch currents and totals. A second run repairs what the OpenDSS file has different from IEEE's run.
use ferrofire::power::feeder::file::{Element, LoadPiece};
use ferrofire::power::feeder::{load_current, read, Class, FeederFile, Network};
use num_complex::Complex64 as C;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const ROOT3: f64 = 1.7320508075688772;

type Totals = BTreeMap<String, [f64; 4]>;
type LoadRow = (String, Option<String>, String, String, [f64; 3], [f64; 3]);

/// What tests/golden/gen_ieee_pes.py reads out of the zips.
#[derive(Deserialize)]
struct Published {
    volts: Vec<(String, u8, f64, f64)>,
    amps: Vec<(String, String, u8, f64, f64)>,
    taps: Vec<(String, u8, f64)>,
    loads: Vec<LoadRow>,
    lines: Vec<(String, String, f64)>,
    input: Totals,
    load: Totals,
}

fn path(p: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(p)
}

fn fixture(n: &str) -> FeederFile {
    read(&path(&format!("tests/fixtures/feeder/ieee{n}.feeder.json"))).unwrap()
}

fn published(n: &str) -> Published {
    let p = path(&format!("target/ieee-pes/ieee_pes_{n}.json"));
    let s = std::fs::read_to_string(&p)
        .unwrap_or_else(|e| panic!("{}: {e} (run make ieee-pes)", p.display()));
    serde_json::from_str(&s).unwrap()
}

/// The feeder file's bus for a published node: the same name, except the regulator outputs and transformer secondaries.
fn alias(n: &str, node: &str) -> String {
    match (n, node) {
        ("13", "XFXFM1") => "634",
        ("34", "RG10") => "814r",
        ("34", "RG11") => "852r",
        ("34", "XF10") => "888",
        ("123", "RG1") => "150r",
        ("123", "RG2") => "9r",
        ("123", "RG3") => "25r",
        ("123", "RG4") => "160r",
        ("123", "XF1") => "61s", // printed with node 61's voltages
        _ => node,
    }
    .to_lowercase()
}

/// `(bus, phase)` of a node, lower case.
fn split(f: &FeederFile, node: usize) -> (String, u8) {
    let (bus, phase) = f.nodes[node].rsplit_once('.').unwrap();
    (bus.to_lowercase(), phase.parse().unwrap())
}

/// The bus an element's conductors `at` sit on.
fn bus_of(f: &FeederFile, e: &Element, at: std::ops::Range<usize>) -> String {
    let node = e.nodes[at].iter().find(|&&i| i >= 0).unwrap();
    split(f, *node as usize).0
}

/// `l` at its published kind, through the regions of `load_current`: at or below `vlowpu` the solver has a constant impedance;
/// between `vlowpu` and `vminpu` the current is linear in the voltage, and flat for twice the power with 0.5 and 2; between
/// `vminpu` and `vmaxpu` it has constant power. `base` is the voltage (kV) the published power belongs to.
fn as_kind(l: &mut LoadPiece, kind: &str, base: f64) {
    l.kv = base;
    (l.vlowpu, l.vminpu, l.vmaxpu) = match kind {
        "Z" => (10.0, 11.0, 12.0),
        "I" => (0.5, 2.0, 3.0),
        "PQ" => (0.1, 0.2, 3.0),
        _ => panic!("load kind {kind}"),
    };
    if kind == "I" {
        (l.kw, l.kvar) = (2.0 * l.kw, 2.0 * l.kvar);
    }
}

#[test]
fn the_load_regions_stand_for_constant_power_current_and_impedance() {
    let s = C::new(170e3, 151e3);
    let vn = 4160.0;
    for (kind, power) in [("PQ", 0), ("I", 1), ("Z", 2)] {
        let mut l = fixture("13").loads[0].clone();
        (l.kw, l.kvar) = (s.re / 1e3, s.im / 1e3);
        as_kind(&mut l, kind, vn / 1e3);
        for m in [0.6, 0.9, 1.0, 1.1, 1.9] {
            let v = C::from_polar(m * vn, 0.7);
            let got = v * load_current(&l, v).conj();
            let want = s * m.powi(power);
            assert!(
                (got - want).norm() < 1e-9 * s.norm(),
                "{kind} at {m} pu: {got} against {want}"
            );
        }
    }
}

/// Settled far past the solver's own stop.
fn settle(net: &mut Network) {
    net.commit().unwrap();
    (0..60).for_each(|_| {
        net.solve_step();
    });
    assert!(net.converged());
}

/// The 34 node fixture has no other test: its solution against OpenDSS's (the 13 and 123: `tests/feeder.rs`).
#[test]
fn ieee34_matches_opendss() {
    let f = fixture("34");
    let mut net = Network::new(&f).unwrap();
    settle(&mut net);
    let worst = (net.voltages().iter().zip(&f.reference.v).zip(&f.node_kv))
        .map(|((v, r), kv)| (v - C::new(r[0], r[1])).norm() / (kv * 1e3))
        .fold(0.0, f64::max);
    println!("ieee34 against OpenDSS: worst {worst:.2e} pu");
    assert!(worst < 1e-6, "{worst:e}");
}

/// Every load piece gets the kind of its row in the published load table; its kW and kvar must be that row's.
fn publish_loads(f: &mut FeederFile, p: &Published) {
    let mut used = 0.0;
    for i in 0..f.loads.len() {
        let l = &f.loads[i];
        let (bus, a) = split(f, l.a as usize);
        let (conn, k, root) = match l.b {
            -1 => ("Y", a, 1.0),
            b => match (a, split(f, b as usize).1) {
                (1, 2) | (2, 1) => ("D", 1, ROOT3),
                (2, 3) | (3, 2) => ("D", 2, ROOT3),
                _ => ("D", 3, ROOT3),
            },
        };
        let k = usize::from(k) - 1;
        // a distributed load sits on a bus inside its line: `mid<node>`, and 670 in the 13
        let at = |r: &LoadRow| match &r.1 {
            None => r.0 == bus,
            Some(b) => bus == format!("mid{b}") || bus == format!("mid{}", r.0) || bus == "670",
        };
        let same = |r: &&LoadRow| {
            r.2 == conn && at(r) && (r.4[k] - l.kw).abs() < 1e-9 && (r.5[k] - l.kvar).abs() < 1e-9
        };
        let row = p.loads.iter().find(same);
        let kind = &row
            .unwrap_or_else(|| panic!("load {} is in no row", l.load))
            .3;
        used += l.kw + l.kvar;
        let base = f.node_kv[l.a as usize] * root;
        as_kind(&mut f.loads[i], kind, base);
    }
    let table: f64 = p.loads.iter().flat_map(|r| r.4.iter().chain(&r.5)).sum();
    assert!((used - table).abs() < 1e-6, "loads {used}, table {table}");
}

fn index(f: &FeederFile, name: &str) -> usize {
    f.elements
        .iter()
        .position(|e| e.name == name)
        .unwrap_or_else(|| panic!("no {name}"))
}

/// A line's Yprim for `k` times its length (nominal pi: series impedance and shunt both grow).
fn stretched(y: &[[f64; 2]], k: f64) -> Vec<[f64; 2]> {
    let n = y.len().isqrt();
    let m = n / 2;
    let at = |r: usize, c: usize| C::new(y[r * n + c][0], y[r * n + c][1]);
    (0..n * n)
        .map(|i| {
            let (r, c) = (i / n, i % n);
            let y = if r / m == c / m {
                let far = at(r, (c + m) % n);
                (at(r, c) + far) * k - far / k
            } else {
                at(r, c) / k
            };
            [y.re, y.im]
        })
        .collect()
}

fn stretch(f: &mut FeederFile, name: &str, k: f64) {
    let i = index(f, name);
    f.elements[i].yprim = stretched(&f.elements[i].yprim, k);
}

/// Every closed switch as a series reactance of `x` ohm.
fn switch_reactance(f: &mut FeederFile, x: f64) {
    for e in f.elements.iter_mut().filter(|e| e.switch) {
        let n = e.nodes.len();
        for (i, y) in e.yprim.iter_mut().enumerate() {
            *y = match (i / n, i % n) {
                (r, c) if r == c => [0.0, -1.0 / x],
                (r, c) if r % (n / 2) == c % (n / 2) => [0.0, 1.0 / x],
                _ => [0.0, 0.0],
            };
        }
    }
}

/// What the OpenDSS file has different from IEEE's run, put right:
/// - 13: the distributed load of line 632-671 sits a third of the way (667 of 2,000 ft); here in the middle, as the 34's do.
/// - 123: lines 80-81 and 89-90 are 175 and 250 ft; here IEEE's lengths. Line 86-87 has configuration 6, as IEEE's table says,
///   but IEEE's printed drops and phase losses are those of configuration 5, which line 60-61 has.
fn repair(f: &mut FeederFile, n: &str, p: &Published) {
    let feet = |a: &str, b: &str| p.lines.iter().find(|l| l.0 == a && l.1 == b).unwrap().2;
    if n == "13" {
        stretch(f, "632670", 1000.0 / 667.0);
        stretch(f, "670671", 1000.0 / 1333.0);
    }
    if n == "123" {
        stretch(f, "l81", feet("80", "81") / 175.0);
        stretch(f, "l89", feet("89", "90") / 250.0);
        let (from, to) = (index(f, "l60"), index(f, "l86"));
        f.elements[to].yprim =
            stretched(&f.elements[from].yprim, feet("86", "87") / feet("60", "61"));
    }
}

/// The published tap of every regulator: ratio 1 + 0.00625 per step.
fn set_taps(net: &mut Network, f: &FeederFile, n: &str, p: &Published) {
    for (i, r) in f.regulators.iter().enumerate() {
        let e = &f.elements[index(f, &r.transformer)];
        let m = e.nodes.len() / 2;
        let at = (usize::from(r.winding) - 1) * m;
        let bus = bus_of(f, e, at..at + m);
        let ganged = m > 2;
        let tap = (p.taps.iter()).find(|t| alias(n, &t.0) == bus && (ganged || t.1 == e.phase[at]));
        let (.., step) = tap.unwrap_or_else(|| panic!("no published tap for {}", r.transformer));
        net.set_tap(i, 1.0 + 0.00625 * step);
    }
}

/// A solved feeder and what the comparison looks up in it.
struct Run {
    f: FeederFile,
    net: Network,
    /// Bus to `(element, terminal, bus at the other end)`, lines and transformers.
    ends: BTreeMap<String, Vec<(usize, usize, String)>>,
}

fn run(f: FeederFile, n: &str, p: &Published) -> Run {
    let mut net = Network::new(&f).unwrap();
    set_taps(&mut net, &f, n, p);
    settle(&mut net);
    let mut ends = BTreeMap::<_, Vec<_>>::new();
    for (i, e) in f.elements.iter().enumerate() {
        if e.enabled && matches!(e.class, Class::Line | Class::Transformer) {
            let m = e.nodes.len() / 2;
            let (a, b) = (bus_of(&f, e, 0..m), bus_of(&f, e, m..2 * m));
            ends.entry(a.clone()).or_default().push((i, 0, b.clone()));
            ends.entry(b).or_default().push((i, 1, a));
        }
    }
    Run { f, net, ends }
}

impl Run {
    fn v(&self, i: isize) -> C {
        if i < 0 {
            C::new(0.0, 0.0)
        } else {
            self.net.voltages()[i as usize]
        }
    }

    fn pu(&self, bus: &str, phase: u8) -> C {
        let name = format!("{bus}.{phase}").to_uppercase();
        let i = self.f.nodes.iter().position(|x| *x == name);
        let i = i.unwrap_or_else(|| panic!("no node {name}"));
        self.net.voltages()[i] / (self.f.node_kv[i] * 1e3)
    }

    /// The current into conductor `c` of element `e`, as it is stamped.
    fn current(&self, e: usize, c: usize) -> C {
        let el = &self.f.elements[e];
        let n = el.nodes.len();
        let s = |c| self.net.conductor_scale(e, c);
        (0..n)
            .map(|j| {
                let y = el.yprim[c * n + j];
                C::new(y[0], y[1]) * s(c) * s(j) * self.v(el.nodes[j])
            })
            .sum()
    }

    /// The current that leaves bus `a` on `phase` in the branch to bus `b`, through buses IEEE does not have (`known` are its).
    /// `a` and `b` are one bus here where IEEE has a transformer secondary beside its bus: the current out of the transformer.
    fn branch(&self, a: &str, b: &str, phase: u8, known: &BTreeSet<String>) -> C {
        for (e, t, next) in &self.ends[a] {
            let el = &self.f.elements[*e];
            let m = el.nodes.len() / 2;
            let c = (t * m..(t + 1) * m).find(|&c| el.phase[c] == phase && el.nodes[c] >= 0);
            let Some(c) = c else { continue };
            if a == b && el.class == Class::Transformer {
                return -self.current(*e, c);
            }
            if a != b && self.leads(a, next, b, known) {
                return self.current(*e, c);
            }
        }
        panic!("no branch {a}-{b} on phase {phase}")
    }

    fn leads(&self, from: &str, at: &str, to: &str, known: &BTreeSet<String>) -> bool {
        at == to
            || !known.contains(at)
                && (self.ends[at].iter())
                    .any(|(.., next)| next != from && self.leads(at, next, to, known))
    }

    /// kW and kvar into the feeder at the terminal-1 end of element `head`, and into the loads.
    fn totals(&self, head: &str) -> (C, C) {
        let e = index(&self.f, head);
        let el = &self.f.elements[e];
        let input =
            (0..el.nodes.len() / 2).map(|c| self.v(el.nodes[c]) * self.current(e, c).conj());
        let load = self.f.loads.iter().map(|l| {
            let v = self.v(l.a) - self.v(l.b);
            v * load_current(l, v).conj()
        });
        (input.sum::<C>() / 1e3, load.sum::<C>() / 1e3)
    }
}

fn degrees(got: C, want: f64) -> f64 {
    ((got.arg().to_degrees() - want + 180.0).rem_euclid(360.0) - 180.0).abs()
}

const COLS: [&str; 7] = [
    "voltage (pu)",
    "voltage angle (deg)",
    "current (A)",
    "current angle (deg)",
    "input (kW)",
    "input (kvar)",
    "losses (kW)",
];

/// The worst difference of each column. Current angles count from 1 A up: a small current is printed too coarsely.
fn gaps(r: &Run, n: &str, p: &Published) -> [f64; 7] {
    let mut g = [0.0f64; 7];
    let mut put = |i: usize, x: f64| {
        assert!(x.is_finite());
        g[i] = g[i].max(x);
    };
    for (node, phase, mag, ang) in p
        .volts
        .iter()
        .filter(|v| (n, v.0.as_str()) != ("123", "610"))
    {
        let v = r.pu(&alias(n, node), *phase);
        put(0, (v.norm() - mag).abs());
        put(1, degrees(v, *ang));
    }
    if n == "123" {
        // 610 is behind a delta-delta transformer: nothing fixes its voltage to ground, so line to line
        let at = |k| {
            let v = p.volts.iter().find(|v| v.0 == "610" && v.1 == k).unwrap();
            C::from_polar(v.2, v.3.to_radians())
        };
        for (a, b) in [(1, 2), (2, 3), (3, 1)] {
            let (got, want) = (r.pu("610", a) - r.pu("610", b), at(a) - at(b));
            put(0, (got.norm() - want.norm()).abs() / ROOT3);
            put(1, degrees(got, want.arg().to_degrees()));
        }
    }
    let known = p.volts.iter().map(|v| alias(n, &v.0)).collect();
    for (a, b, phase, mag, ang) in &p.amps {
        let i = r.branch(&alias(n, a), &alias(n, b), *phase, &known);
        put(2, (i.norm() - mag).abs());
        if *mag >= 1.0 {
            put(3, degrees(i, *ang));
        }
    }
    let head = match n {
        "13" => "650632",
        "34" => "l1",
        _ => "sw1",
    };
    let (input, load) = r.totals(head);
    put(4, (input.re - p.input["kW"][3]).abs());
    put(5, (input.im - p.input["kVAr"][3]).abs());
    put(
        6,
        (input.re - load.re - p.input["kW"][3] + p.load["kW"][3]).abs(),
    );
    g
}

#[test]
#[ignore = "manual: make ieee-pes"]
fn the_feeders_match_the_solutions_ieee_published() {
    let mut md = format!(
        "| feeder | network | {} |\n|{}\n",
        COLS.join(" | "),
        "---|".repeat(9)
    );
    let mut bad = vec![];
    for n in ["13", "34", "123"] {
        let p = published(n);
        let mut f = fixture(n);
        publish_loads(&mut f, &p);
        let mut row = |what: &str, f: &FeederFile| {
            let g = gaps(&run(f.clone(), n, &p), n, &p);
            let cells: Vec<String> = g.iter().map(|x| format!("{x:.2e}")).collect();
            md += &format!("| {n} | {what} | {} |\n", cells.join(" | "));
            for (i, gate) in GATES
                .iter()
                .find(|x| (x.0, x.1) == (n, what))
                .unwrap()
                .2
                .iter()
                .enumerate()
            {
                if g[i] >= *gate {
                    bad.push(format!(
                        "{n} {what}: {} {:.3e} >= {gate:.1e}",
                        COLS[i], g[i]
                    ));
                }
            }
            g[0]
        };
        let raw = row("OpenDSS file", &f);
        if n != "34" {
            repair(&mut f, n, &p);
            let repaired = row("repaired", &f);
            assert!(repaired < raw / 2.0, "{n}: the repair explains the gap");
        }
        if n == "123" {
            switch_reactance(&mut f, SWITCH_X);
            row("repaired, switch reactance", &f);
        }
        // the gates can fail: one tap a step off, or every load at constant power
        let gate = GATES.iter().rfind(|x| x.0 == n).unwrap().2[0];
        let mut p = p;
        p.taps[0].2 += 1.0;
        let tap = gaps(&run(f.clone(), n, &p), n, &p)[0];
        p.taps[0].2 -= 1.0;
        for l in &mut p.loads {
            l.3 = "PQ".into();
        }
        let mut f = fixture(n);
        publish_loads(&mut f, &p);
        repair(&mut f, n, &p);
        let power = gaps(&run(f, n, &p), n, &p)[0];
        println!("{n}: a tap step off {tap:.2e} pu, constant power loads {power:.2e} pu, gate {gate:.1e}");
        assert!(
            tap > 2.0 * gate && power > 2.0 * gate,
            "{n}: {tap:e}, {power:e}"
        );
    }
    println!("{md}");
    std::fs::write(path("target/ieee-pes/report.md"), &md).unwrap();
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Ohm. Fitted, not published: IEEE prints an angle step of 0.01 to 0.02 degree and no loss across the 123's switches, so its
/// run had a small reactance there, and OpenDSS's file has 1e-6 ohm.
const SWITCH_X: f64 = 1.6e-3;

type Gate = (&'static str, &'static str, [f64; 7]);
/// 1.1 to 1.8 times the measured gap (docs/verification.md names the cause of each), close to the print precision (0.0001 pu,
/// 0.01 degree, 0.01 A) in the last row, where nothing else is left. The "OpenDSS file" rows of the 13 and 123 pin a known gap.
const GATES: [Gate; 6] = [
    (
        "13",
        "OpenDSS file",
        [1.5e-3, 0.07, 1.0, 0.2, 1.0, 4.5, 1.1],
    ),
    ("13", "repaired", [3.5e-4, 0.03, 0.2, 0.04, 0.25, 0.4, 0.06]),
    (
        "34",
        "OpenDSS file",
        [2e-4, 0.05, 0.02, 0.04, 0.12, 0.55, 0.08],
    ),
    (
        "123",
        "OpenDSS file",
        [1.6e-3, 0.12, 0.14, 0.12, 0.01, 1.8, 0.45],
    ),
    ("123", "repaired", [4e-4, 0.06, 0.09, 0.07, 0.45, 2.4, 0.02]),
    (
        "123",
        "repaired, switch reactance",
        [1e-4, 0.01, 0.01, 0.02, 2e-3, 0.12, 2e-3],
    ),
];
