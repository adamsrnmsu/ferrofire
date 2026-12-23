//! Protocol client and server tests that also run on macOS, in one binary that links once.
//! `make test-one T=<file>` runs one of them.

#[path = "../common/mod.rs"]
mod common;
#[cfg(feature = "proto-iccp")]
#[path = "../common/iccp_client.rs"]
mod iccp_client;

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

#[path = "../dnp3_golden.rs"]
mod dnp3_golden;
#[path = "../hil_fd.rs"]
mod hil_fd;
#[path = "../iccp_net.rs"]
mod iccp_net;
#[path = "../iec61850_net.rs"]
mod iec61850_net;
#[path = "../modbus_golden.rs"]
mod modbus_golden;
#[path = "../modbus_net.rs"]
mod modbus_net;
#[path = "../scpi_client.rs"]
mod scpi_client;
#[path = "../scpi_golden.rs"]
mod scpi_golden;
#[path = "../scpi_hislip.rs"]
mod scpi_hislip;
#[path = "../scpi_transport_golden.rs"]
mod scpi_transport_golden;
