//! Model, command line and field device tests that also run on macOS, in one binary that links once.
//! `make test-one T=<file>` runs one of them.

#[path = "../common/mod.rs"]
mod common;

mod fd_flap;
mod fd_robust;
mod fielddevice;
mod health;
mod toolchain;

#[path = "../bench.rs"]
mod bench;
#[path = "../bennu.rs"]
mod bennu;
#[path = "../blame.rs"]
mod blame;
#[path = "../chlorine.rs"]
mod chlorine;
#[path = "../cli.rs"]
mod cli;
#[path = "../diagram.rs"]
mod diagram;
#[path = "../explain.rs"]
mod explain;
#[path = "../feeder.rs"]
mod feeder;
#[path = "../gt.rs"]
mod gt;
#[path = "../hil_diagram.rs"]
mod hil_diagram;
#[path = "../lu.rs"]
mod lu;
#[path = "../margin.rs"]
mod margin;
#[path = "../pipes.rs"]
mod pipes;
#[path = "../prove.rs"]
mod prove;
#[path = "../pull.rs"]
mod pull;
#[path = "../pump.rs"]
mod pump;
#[path = "../robust.rs"]
mod robust;
#[path = "../simulink.rs"]
mod simulink;
#[path = "../st.rs"]
mod st;
#[path = "../studio_workspace.rs"]
mod studio_workspace;
#[path = "../water.rs"]
mod water;
#[path = "../waterway.rs"]
mod waterway;
