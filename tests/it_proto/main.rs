//! Protocol client and server tests that also run on macOS, folded into one binary (one module per old test file).

#[path = "../common/mod.rs"]
mod common;

mod cmdif_net;
mod dnp3_robust;
mod dnp3_udp;
mod elastic_tls;
mod iec104_net;
mod iec61850_robust;
mod iec61850_rtu;
mod modbus_clients;
mod scpi_controller;
mod scpi_vxi11;
