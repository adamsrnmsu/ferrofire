//! The feeder report: each phase node against a voltage range and each line and transformer against its OpenDSS
//! `NormAmps`, worked out from a `FeederSnapshot`. The snapshot holds numbers only (the run thread copies it between
//! two ticks), and the names travel in an `Arc<FeederInfo>` that `Feeder::new` builds once.

use crate::power::analyze::{BusStatus, Violation, ViolationKind};
use serde::Serialize;
use std::sync::Arc;

/// ANSI C84.1 Range A, per unit.
pub const RANGE_A: (f64, f64) = (0.95, 1.05);
pub const FEEDER_UNSOLVED: &str = "The feeder is still solving. Press Analyze again.";

/// What an element is. A report has the first four, a picture all of them.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ElemRole {
    Line,
    Switch,
    Transformer,
    Regulator,
    Capacitor,
    Reactor,
    Load,
}

/// A phase node: `node` is `bus_<bus>.<node number>`, `tag` the bus tag that publishes it (none past the third node of
/// the bus), `index` its place in the file's `nodes`.
#[derive(Debug)]
pub struct NodeInfo {
    pub node: String,
    pub tag: Option<String>,
    pub index: usize,
    pub kv: f64,
}

/// A line or transformer. `amps[k]` is the tag index and name of the terminal 1 current magnitude of node number `k + 1`.
#[derive(Debug)]
pub struct ElemInfo {
    pub device: String,
    pub role: ElemRole,
    pub e: usize,
    pub amps: [Option<(usize, String)>; 3],
    pub norm_amps: Option<f64>,
    pub emerg_amps: Option<f64>,
}

#[derive(Debug, Default)]
pub struct FeederInfo {
    pub ratings: bool,
    pub nodes: Vec<NodeInfo>,
    pub elements: Vec<ElemInfo>,
}

/// The solved feeder as numbers, in the order of `info`.
#[derive(Clone, Debug)]
pub struct FeederSnapshot {
    pub info: Arc<FeederInfo>,
    pub vmin: f64,
    pub vmax: f64,
    pub converged: bool,
    pub vm: Vec<f64>,
    pub va: Vec<f64>,
    pub live: Vec<bool>,
    pub on: Vec<bool>,
    pub amps: Vec<[f64; 3]>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct FeederReport {
    pub converged: bool,
    pub error: Option<String>,
    pub vmin: f64,
    pub vmax: f64,
    pub ratings: bool,
    pub nodes: Vec<NodeRes>,
    pub elements: Vec<ElemRes>,
    pub violations: Vec<Violation>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct NodeRes {
    pub node: String,
    pub tag: Option<String>,
    pub kv: f64,
    pub vm: f64,
    pub va: f64,
    pub status: BusStatus,
}

/// `amps` is the worst terminal 1 phase current and `phase` its node number (both 0 for an open element).
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct ElemRes {
    pub device: String,
    pub role: ElemRole,
    pub on: bool,
    pub amps: f64,
    pub phase: u8,
    pub norm_amps: Option<f64>,
    pub emerg_amps: Option<f64>,
    pub loading: Option<f64>,
}

fn node_res(s: &FeederSnapshot, i: usize) -> NodeRes {
    let n = &s.info.nodes[i];
    let vm = s.vm[i];
    let status = match () {
        _ if !s.live[i] => BusStatus::Dead,
        _ if vm < s.vmin => BusStatus::Low,
        _ if vm > s.vmax => BusStatus::High,
        _ => BusStatus::Ok,
    };
    NodeRes {
        node: n.node.clone(),
        tag: n.tag.clone(),
        kv: n.kv,
        vm,
        va: s.va[i],
        status,
    }
}

/// The worst phase of an element's terminal 1 current and its node number; (0, 0) while the element is open.
fn worst(el: &ElemInfo, on: bool, amps: &[f64; 3]) -> (f64, u8) {
    let mut best = (0.0, 0);
    for k in (0..3).filter(|&k| on && el.amps[k].is_some()) {
        if best.1 == 0 || amps[k] > best.0 {
            best = (amps[k], k as u8 + 1);
        }
    }
    best
}

fn elem_res(s: &FeederSnapshot, i: usize) -> ElemRes {
    let el = &s.info.elements[i];
    let (amps, phase) = worst(el, s.on[i], &s.amps[i]);
    let loading = el
        .norm_amps
        .filter(|&n| s.info.ratings && n > 0.0 && s.on[i])
        .map(|n| 100.0 * amps / n);
    ElemRes {
        device: el.device.clone(),
        role: el.role,
        on: s.on[i],
        amps,
        phase,
        norm_amps: el.norm_amps,
        emerg_amps: el.emerg_amps,
        loading,
    }
}

fn violations(s: &FeederSnapshot, nodes: &[NodeRes], elements: &[ElemRes]) -> Vec<Violation> {
    let volt = nodes.iter().filter_map(|n| {
        let (kind, limit) = match n.status {
            BusStatus::Low => (ViolationKind::LowVoltage, s.vmin),
            BusStatus::High => (ViolationKind::HighVoltage, s.vmax),
            _ => return None,
        };
        Some(Violation {
            kind,
            element: n.node.clone(),
            value: n.vm,
            limit,
            tags: n.tag.iter().cloned().collect(),
        })
    });
    let heat = elements.iter().zip(&s.info.elements).filter_map(|(r, el)| {
        let loading = r.loading.filter(|&l| l > 100.0)?;
        Some(Violation {
            kind: ViolationKind::Thermal,
            element: r.device.clone(),
            value: loading,
            limit: 100.0,
            tags: el.amps[usize::from(r.phase) - 1]
                .iter()
                .map(|(_, t)| t.clone())
                .collect(),
        })
    });
    let mut v: Vec<Violation> = volt.chain(heat).collect();
    v.sort_by(|a, b| (a.kind, &a.element).cmp(&(b.kind, &b.element)));
    v
}

/// Judge a snapshot. A feeder that has not converged gets its rows and no violations, because they would come from
/// numbers in the middle of a solve.
pub fn report(s: &FeederSnapshot) -> FeederReport {
    let nodes: Vec<NodeRes> = (0..s.vm.len()).map(|i| node_res(s, i)).collect();
    let elements: Vec<ElemRes> = (0..s.on.len()).map(|i| elem_res(s, i)).collect();
    let (error, violations) = if s.converged {
        (None, violations(s, &nodes, &elements))
    } else {
        (Some(FEEDER_UNSOLVED.to_string()), vec![])
    };
    FeederReport {
        converged: s.converged,
        error,
        vmin: s.vmin,
        vmax: s.vmax,
        ratings: s.info.ratings,
        nodes,
        elements,
        violations,
    }
}
