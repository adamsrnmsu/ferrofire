//! ferrofire: process (and, later, power-flow) simulator. `model` is the engine core; `simulink` is the shm
//! frontend that stands in for the Simulink-generated solver.

#![deny(unsafe_code)] // allowed only in `sys`, `simulink::ipc` and `helics::ffi`

pub mod bench;
pub mod bennu;
pub mod blame;
pub mod breakpoint;
pub mod bundle;
pub mod clock;
pub mod datagram;
pub mod diff;
pub mod doctor;
#[cfg(feature = "elastic")]
pub mod elastic;
pub mod expr;
pub mod fd;
#[cfg(feature = "elastic")]
pub mod groundtruth;
pub mod gt;
pub mod health;
pub mod helics;
pub mod hint;
pub mod hw;
#[cfg(feature = "studio")]
pub mod lessons;
pub mod log;
pub mod margin;
pub mod model;
#[cfg(feature = "proto-opcua")]
pub mod opc;
pub mod power;
pub mod probe;
#[cfg(feature = "studio")]
pub mod prove;
pub mod pull;
pub mod pypower;
pub mod rewind;
pub mod scpi;
pub mod simulink;
#[cfg(feature = "studio")]
pub mod studio;
pub mod sys;
pub mod templates;
#[cfg(test)]
#[path = "../tests/common/ports.rs"]
mod test_ports;
pub mod top;
pub mod trace;
pub mod transport;
pub mod tui;
pub mod watch;

/// The waterway lock, used by the simulink adapter when no `--model` / `./model.yaml` is given.
pub const WATERWAY_YAML: &str = include_str!("../data/models/waterway.yaml");
