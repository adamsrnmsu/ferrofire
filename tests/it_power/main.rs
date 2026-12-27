//! Power flow, dynamics and verification tests that run on Linux only, in one binary that links once.
//! `make test-one T=<file>` runs one of them.

#[path = "../common/mod.rs"]
mod common;

#[path = "../analyze_power.rs"]
mod analyze_power;
#[path = "../eval_golden.rs"]
mod eval_golden;
#[path = "../ibr.rs"]
mod ibr;
#[path = "../ieee9.rs"]
mod ieee9;
#[path = "../industrial.rs"]
mod industrial;
#[path = "../islands.rs"]
mod islands;
#[path = "../power.rs"]
mod power;
#[path = "../power_fixes.rs"]
mod power_fixes;
#[path = "../power_ramp.rs"]
mod power_ramp;
#[path = "../power_tags.rs"]
mod power_tags;
#[path = "../verify_analyze.rs"]
mod verify_analyze;
#[path = "../verify_cpf.rs"]
mod verify_cpf;
#[path = "../verify_dynamics.rs"]
mod verify_dynamics;
#[path = "../verify_engine.rs"]
mod verify_engine;
#[path = "../verify_ieee8500_published.rs"]
mod verify_ieee8500_published;
#[path = "../verify_ieee9_rocof.rs"]
mod verify_ieee9_rocof;
#[path = "../verify_ieee_pes.rs"]
mod verify_ieee_pes;
#[path = "../verify_islands.rs"]
mod verify_islands;
#[path = "../verify_mips.rs"]
mod verify_mips;
#[path = "../verify_net1.rs"]
mod verify_net1;
#[path = "../verify_opf.rs"]
mod verify_opf;
#[path = "../verify_power.rs"]
mod verify_power;
#[path = "../verify_ptdf.rs"]
mod verify_ptdf;
#[path = "../verify_sc.rs"]
mod verify_sc;
#[path = "../verify_tamu.rs"]
mod verify_tamu;
#[path = "../verify_tr18.rs"]
mod verify_tr18;
#[path = "../verify_water.rs"]
mod verify_water;
