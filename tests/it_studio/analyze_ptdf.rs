//! Studio Analyze, tier 2a: the DC N-1 screen and the branch sensitivity view.
use ferrofire::power::case::{self, *};
use ferrofire::power::pf;
use ferrofire::power::ptdf::{dc_factors, screen, sensitivity, SENS_TOP};
use ferrofire::power::{Islands, Power, Snapshot};
use serde_json::Value;

fn committed(name: &str) -> Snapshot {
    let c = case::load_file(std::path::Path::new(&format!(
        "tests/golden/committed/{name}.py"
    )))
    .unwrap();
    let mut p = Power::new_with(c, Islands::Fail, (false, true), &[], &[]).unwrap();
    p.solve();
    p.snapshot()
}

/// The base solve of a snapshot as `analyze::opts` sets it (committed cases: no deenergize, no prefer).
fn base(s: &Snapshot) -> Case {
    let o = pf::Opts {
        enforce_q_lims: true,
        ..Default::default()
    };
    pf::runpf(&s.case, &o).unwrap().case
}

fn rated(b: &BranchRow, pf: f64) -> Option<f64> {
    let r = if b[RATE_C] > 0.0 {
        b[RATE_C]
    } else {
        b[RATE_A]
    };
    (r > 0.0).then(|| 100.0 * pf.hypot(b[QF]) / r)
}

#[test]
fn a_bridge_splits_the_grid_and_carries_no_number() {
    let s = committed("case9");
    let sc = screen(&s).unwrap();
    let row = sc
        .rows
        .iter()
        .find(|r| r.element == "branch-1_1-4")
        .unwrap();
    assert!(row.splits && row.worst.is_none());
    let v: Value = serde_json::from_str(&serde_json::to_string(&sc).unwrap()).unwrap();
    for r in v["rows"].as_array().unwrap() {
        if r["splits"].as_bool().unwrap() {
            assert!(r["worst"].is_null() && r["overloads"] == 0, "{r}");
        } else {
            let w = r["worst"].as_array().unwrap();
            assert!(
                w[0].is_string() && w[1].as_f64().unwrap().is_finite(),
                "{r}"
            );
        }
    }
}

#[test]
fn screen_rows_match_the_formula() {
    let s = committed("case14");
    let dc = dc_factors(&s.case).unwrap();
    let base = base(&s);
    let sc = screen(&s).unwrap();
    let row = sc.rows.iter().find(|r| !r.splits).unwrap();
    let k = s.branch_dev.iter().position(|d| *d == row.element).unwrap();
    let mut worst: Option<(String, f64)> = None;
    let mut over = 0;
    for l in dc.branches().filter(|&l| l != k) {
        let pf = base.branch[l][PF] + dc.lodf(l, k).unwrap() * base.branch[k][PF];
        if let Some(x) = rated(&base.branch[l], pf) {
            over += usize::from(x > 100.0);
            if worst.as_ref().is_none_or(|w| x > w.1) {
                worst = Some((s.branch_dev[l].clone(), x));
            }
        }
    }
    let (got, want) = (row.worst.clone().unwrap(), worst.unwrap());
    assert_eq!(got.0, want.0);
    assert!((got.1 - want.1).abs() < 1e-9);
    assert_eq!(row.overloads, over);
}

#[test]
fn screen_puts_the_worst_first() {
    let sc = screen(&committed("case14")).unwrap();
    let n = sc.rows.iter().take_while(|r| !r.splits).count();
    assert!(sc.rows[n..].iter().all(|r| r.splits));
    let w: Vec<f64> = sc.rows[..n]
        .iter()
        .map(|r| r.worst.as_ref().map_or(-1.0, |w| w.1))
        .collect();
    assert!(w.windows(2).all(|p| p[0] >= p[1]), "{w:?}");
}

#[test]
fn sensitivity_of_a_branch_lists_its_top_factors() {
    let s = committed("case14");
    let base = base(&s);
    let r = sensitivity(&s, "branch-1_1-2").unwrap();
    assert_eq!(r.flow_mw, base.branch[0][PF]);
    assert!(r.buses.len() <= SENS_TOP && !r.buses.is_empty());
    assert!(r.buses.iter().all(|b| b.1.abs() > 1e-9 && b.0 != "bus-1"));
    assert!(r.buses.windows(2).all(|p| p[0].1.abs() >= p[1].1.abs()));
    assert!(r.gens.len() <= SENS_TOP && r.outages.len() <= SENS_TOP);
    assert!(r.gens.windows(2).all(|p| p[0].1.abs() >= p[1].1.abs()));
    assert!(r
        .outages
        .windows(2)
        .all(|p| p[0].flow_mw.abs() >= p[1].flow_mw.abs()));
    let dc = dc_factors(&s.case).unwrap();
    for o in &r.outages {
        let k = s.branch_dev.iter().position(|d| *d == o.element).unwrap();
        assert_eq!(dc.splits(k), Some(false));
        assert_eq!(o.lodf, dc.lodf(0, k).unwrap());
        assert!((o.flow_mw - (base.branch[0][PF] + o.lodf * base.branch[k][PF])).abs() < 1e-9);
        assert_eq!(o.loading, rated(&base.branch[0], o.flow_mw));
    }
    let g = &r.gens[0];
    assert!(s.gen_dev.contains(&g.0) && g.1.abs() > 1e-9);
}

#[test]
fn sensitivity_refuses_unknown_and_open_branches() {
    let mut s = committed("case14");
    assert_eq!(
        sensitivity(&s, "branch-9_9-9").unwrap_err(),
        "No branch `branch-9_9-9` in this power model"
    );
    s.case.branch[0][BR_STATUS] = 0.0;
    assert_eq!(
        sensitivity(&s, "branch-1_1-2").unwrap_err(),
        "`branch-1_1-2` is out of service or not connected to the reference bus"
    );
}
